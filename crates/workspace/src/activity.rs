use std::collections::{BTreeMap, BTreeSet};

use taco_protocol::{
    ActivityEntry, ActivityEvent, ActivityKind, Author, Board, StartSource, TerminalId,
};

use crate::asking::{context_text, nudge_text};
use crate::board::{SessionBoard, read_state};
use crate::history::{History, SessionKey, shown_entry};
use crate::log::{Log, line_of};
use crate::outbound::Outbound;
use crate::storage::Storage;
use crate::stored::Stored;

mod expiry;
mod panel;
mod recording;
mod searched;

/// How long a session's log is kept after its last write.
pub(crate) const KEPT_LOG_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Agent Activity for every terminal: the sessions' logs and boards, each terminal's history and the terminal the panel watches.
#[derive(Default)]
pub(crate) struct Activity {
    logs: BTreeMap<SessionKey, Log>,
    boards: BTreeMap<SessionKey, SessionBoard>,
    histories: BTreeMap<TerminalId, History>,
    /// What each session's background subagents were started for, by subagent id.
    subagents: BTreeMap<SessionKey, BTreeMap<String, String>>,
    /// The terminal Agent Activity shows; it is sent each entry as it is logged.
    watched: Option<TerminalId>,
    /// The sessions whose state file a newer build wrote, until the workspace keeps those files aside.
    newer_states: Vec<SessionKey>,
}

/// Where a hook call lands: its terminal, its session, and the session the terminal's agent is on.
#[derive(Clone, Copy)]
pub(crate) struct Landing<'a> {
    pub terminal: &'a TerminalId,
    pub session: &'a SessionKey,
    pub current: Option<&'a SessionKey>,
}

// A session's board is read from its state file the first time it is needed.
fn loaded_board<'a>(
    boards: &'a mut BTreeMap<SessionKey, SessionBoard>,
    newer_states: &mut Vec<SessionKey>,
    storage: &dyn Storage,
    session: &SessionKey,
) -> &'a mut SessionBoard {
    let entry = boards.entry(session.clone());
    entry.or_insert_with(|| {
        let Some(text) = storage.read_state(session) else {
            return SessionBoard::default();
        };
        match read_state(&text) {
            Stored::Read(board) => board,
            Stored::Newer => {
                newer_states.push(session.clone());
                SessionBoard::default()
            }
            Stored::Unreadable => SessionBoard::default(),
        }
    })
}

// A session's log is read from storage the first time it is needed.
fn loaded_log<'a>(
    logs: &'a mut BTreeMap<SessionKey, Log>,
    storage: &dyn Storage,
    session: &SessionKey,
) -> &'a mut Log {
    let entry = logs.entry(session.clone());
    entry.or_insert_with(|| {
        let lines = storage.read_log(session);
        Log::from_lines(&lines)
    })
}

fn write_log(
    storage: &mut dyn Storage,
    session: &SessionKey,
    log: &Log,
    entry: &ActivityEntry,
    rewrite: bool,
) -> bool {
    if rewrite {
        let lines = log.lines();
        return storage.rewrite_log(session, &lines);
    }
    let Some(line) = line_of(entry) else {
        return false;
    };
    storage.append_log(session, &line)
}

fn write_board(storage: &mut dyn Storage, session: &SessionKey, board: &SessionBoard) {
    if let Some(text) = board.text() {
        storage.write_state(session, &text);
    }
}

impl Activity {
    /// Replaces each newer state file found since the last call with this build's, which keeps the newer one aside first; says whether there was any.
    pub(crate) fn keep_newer_states(&mut self, storage: &mut dyn Storage) -> bool {
        let pending = std::mem::take(&mut self.newer_states);
        for session in &pending {
            if let Some(board) = self.boards.get(session) {
                write_board(storage, session, board);
            }
        }
        !pending.is_empty()
    }

    pub(crate) fn session_context(
        &mut self,
        storage: &mut dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        source: StartSource,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) -> Option<String> {
        let joined = self.history_of(terminal).start(session);
        if source == StartSource::Cleared {
            self.mark_previous_cleared(storage, terminal, session, now_ms);
        }
        let landing = Landing {
            terminal,
            session,
            current: Some(session),
        };
        self.reload_if_joined(storage, landing, joined, out);
        let started = ActivityKind::SessionStarted { source };
        self.log_entry(storage, terminal, session, out, |log| {
            log.append(Author::App, started, now_ms)
        });
        if source != StartSource::Compacted {
            return None;
        }
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
        let mut now = None;
        if let Some(line) = &board.now {
            now = Some(line.text.clone());
        }
        let log = loaded_log(&mut self.logs, storage, session);
        let notes = log.notes_newest_first();
        context_text(now.as_deref(), &notes)
    }

    pub(crate) fn stop_nudge(
        &mut self,
        storage: &dyn Storage,
        session: &SessionKey,
        directory: Option<&str>,
    ) -> Option<String> {
        let log = loaded_log(&mut self.logs, storage, session);
        let steps = log.open_steps();
        nudge_text(&steps, directory)
    }

    pub(crate) fn asked_for_note(
        &mut self,
        storage: &mut dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) {
        let joined = self.history_of(terminal).include(session);
        let landing = Landing {
            terminal,
            session,
            current: Some(session),
        };
        self.reload_if_joined(storage, landing, joined, out);
        self.log_entry(storage, terminal, session, out, |log| {
            log.append(Author::App, ActivityKind::AskedForNote, now_ms)
        });
    }

    // Closing a terminal deletes no file: only what no open terminal shows leaves memory.
    pub(crate) fn terminal_exited(&mut self, terminal: &TerminalId) {
        self.histories.remove(terminal);
        if self.watched.as_ref() == Some(terminal) {
            self.watched = None;
        }
        let mut held = BTreeSet::new();
        for history in self.histories.values() {
            for shown in history.shown() {
                held.insert(shown.session.clone());
            }
        }
        self.logs.retain(|session, _| held.contains(session));
        self.boards.retain(|session, _| held.contains(session));
        self.subagents.retain(|session, _| held.contains(session));
    }

    pub(crate) fn histories(&self) -> &BTreeMap<TerminalId, History> {
        &self.histories
    }

    pub(crate) fn restore_history(&mut self, terminal: &TerminalId, history: History) {
        self.histories.insert(terminal.clone(), history);
    }

    pub(crate) fn agent_started(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        cwd: &str,
        shown_before: Option<Board>,
        out: &mut Vec<Outbound>,
    ) {
        let Landing {
            terminal,
            session,
            current: current_session,
        } = landing;
        let joined = self.history_of(terminal).start(session);
        self.lift_cleared_mark(storage, session);
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
        let known_cwd = board.cwd.as_deref() == Some(cwd);
        if !known_cwd {
            board.cwd = Some(cwd.to_string());
            write_board(storage, session, board);
        }
        // a new session hides the last one's now line
        self.board_changed(storage, terminal, current_session, shown_before, out);
        self.reload_if_joined(storage, landing, joined, out);
    }

    fn history_of(&mut self, terminal: &TerminalId) -> &mut History {
        let entry = self.histories.entry(terminal.clone());
        entry.or_default()
    }

    fn lift_cleared_mark(&mut self, storage: &mut dyn Storage, session: &SessionKey) {
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
        if board.cleared_ms.is_none() {
            return;
        }
        board.cleared_ms = None;
        write_board(storage, session, board);
    }

    // A clear ends the session shown just before the one it starts.
    fn mark_previous_cleared(
        &mut self,
        storage: &mut dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        now_ms: u64,
    ) {
        let Some(history) = self.histories.get(terminal) else {
            return;
        };
        let Some(before) = history.before(session) else {
            return;
        };
        let cleared = before.session.clone();
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, &cleared);
        board.cleared_ms = Some(now_ms);
        write_board(storage, &cleared, board);
    }

    fn log_entry(
        &mut self,
        storage: &mut dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        out: &mut Vec<Outbound>,
        append: impl FnOnce(&mut Log) -> ActivityEntry,
    ) {
        let log = loaded_log(&mut self.logs, storage, session);
        let entry = append(log);
        let rewrite = log.needs_rewrite();
        let succeeded = write_log(storage, session, log, &entry, rewrite);
        log.file_written(rewrite, succeeded);
        if self.watched.as_ref() != Some(terminal) {
            return;
        }
        let Some(history) = self.histories.get(terminal) else {
            return;
        };
        let Some(slot) = history.slot_of(session) else {
            return;
        };
        let shown = shown_entry(entry, slot);
        let appended = ActivityEvent::Appended {
            terminal: terminal.clone(),
            entry: shown,
        };
        out.push(Outbound::Activity(appended));
    }
}
