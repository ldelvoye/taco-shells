use std::collections::{BTreeMap, BTreeSet};

use taco_agents::{EntryRead, Found, PullRequestSeen};
use taco_protocol::{
    ActivityEntry, ActivityEvent, ActivityKind, ActivityRequest, Author, Board, LineFrom, Peer,
    SharedTarget, SharedThing, StartSource, TerminalId,
};

use crate::asking::{context_text, nudge_text};
use crate::board::{NowLine, Seen, SessionBoard, Sharing, merged_shared};
use crate::history::{History, Joined, SessionKey, page_across, placed, shown_entry};
use crate::log::{Log, PAGE, Page, line_of};
use crate::lookup::Written;
use crate::outbound::Outbound;
use crate::storage::Storage;

const UNKNOWN_SUBAGENT: &str = "subagent";
/// How a stored line of each kind a lookup reads begins its `kind`; a quote inside a text is escaped, so no text holds one.
const SEARCHED_KINDS: [&str; 2] = [r#"{"Asked":"#, r#"{"Note":"#];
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
}

/// Where a hook call lands: its terminal, its session, and the session the terminal's agent is on.
#[derive(Clone, Copy)]
pub(crate) struct Landing<'a> {
    pub terminal: &'a TerminalId,
    pub session: &'a SessionKey,
    pub current: Option<&'a SessionKey>,
}

/// What a lookup reads of one session.
pub(crate) struct SessionWriting {
    pub written: Vec<Written>,
    pub now: Option<String>,
    pub cleared: bool,
    pub cwd: Option<String>,
}

// A session's board is read from its state file the first time it is needed.
fn loaded_board<'a>(
    boards: &'a mut BTreeMap<SessionKey, SessionBoard>,
    storage: &dyn Storage,
    session: &SessionKey,
) -> &'a mut SessionBoard {
    let entry = boards.entry(session.clone());
    entry.or_insert_with(|| {
        let text = storage.read_state(session);
        SessionBoard::from_text(text)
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

fn written_of_entry(entry: &ActivityEntry) -> Option<Written> {
    let (from, text) = match &entry.kind {
        ActivityKind::Asked { text } => (LineFrom::Prompt, text),
        ActivityKind::Note { text, .. } => (LineFrom::Note, text),
        _ => return None,
    };
    let written = Written {
        at_ms: Some(entry.at_ms),
        from,
        text: text.clone(),
    };
    Some(written)
}

fn written_of_thing(thing: &SharedThing) -> Written {
    let mut parts = vec![thing.title.clone()];
    match &thing.target {
        SharedTarget::Link { url } => parts.push(url.clone()),
        SharedTarget::File { path } => parts.push(path.clone()),
        SharedTarget::PullRequest { url, number, .. } => {
            if let Some(url) = url {
                parts.push(url.clone());
            }
            parts.push(format!("#{number}"));
        }
        SharedTarget::Text { .. } => {}
    }
    let text = parts.join(" ");
    Written {
        at_ms: Some(thing.at_ms),
        from: LineFrom::Shared,
        text,
    }
}

impl Activity {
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
        let board = loaded_board(&mut self.boards, storage, session);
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

    pub(crate) fn request(
        &mut self,
        storage: &dyn Storage,
        request: ActivityRequest,
        held: bool,
        current_session: Option<&SessionKey>,
    ) -> Vec<Outbound> {
        let event = match request {
            ActivityRequest::Watch { terminal } => {
                self.watched = terminal.clone();
                let Some(terminal) = terminal else {
                    return Vec::new();
                };
                if !held {
                    return Vec::new();
                }
                self.loaded(storage, &terminal, current_session)
            }
            ActivityRequest::Older { terminal, before } => {
                if !held {
                    return Vec::new();
                }
                let page = self.page_of(storage, &terminal, Some(before));
                ActivityEvent::Older {
                    terminal,
                    entries: page.entries,
                    complete: page.complete,
                }
            }
            ActivityRequest::Body { terminal, thing } => {
                if !held {
                    return Vec::new();
                }
                let body = self.body_of(storage, &terminal, thing);
                ActivityEvent::Body {
                    terminal,
                    thing,
                    body,
                }
            }
        };
        vec![Outbound::Activity(event)]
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

    /// Deletes every session written longer ago than `KEPT_LOG_MS` that is not the newest of a terminal in `open`; says whether any history changed.
    pub(crate) fn sweep(
        &mut self,
        storage: &mut dyn Storage,
        open: &[TerminalId],
        now_ms: u64,
    ) -> bool {
        let mut newest = BTreeSet::new();
        for terminal in open {
            let Some(history) = self.histories.get(terminal) else {
                continue;
            };
            if let Some(last) = history.last() {
                newest.insert(last.session.clone());
            }
        }
        let stored = storage.activity_sessions();
        let mut deleted = Vec::new();
        for session in stored {
            if newest.contains(&session) {
                continue;
            }
            let Some(written) = storage.activity_written_ms(&session) else {
                continue;
            };
            let age = now_ms.saturating_sub(written);
            if age <= KEPT_LOG_MS {
                continue;
            }
            storage.delete_log(&session);
            storage.delete_state(&session);
            deleted.push(session);
        }
        let mut changed = false;
        for session in &deleted {
            self.logs.remove(session);
            self.boards.remove(session);
            self.subagents.remove(session);
            for history in self.histories.values_mut() {
                if history.slot_of(session).is_some() {
                    history.forget(session);
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn histories(&self) -> &BTreeMap<TerminalId, History> {
        &self.histories
    }

    pub(crate) fn restore_history(&mut self, terminal: &TerminalId, history: History) {
        self.histories.insert(terminal.clone(), history);
    }

    /// Every session with a log or a state file, loaded or not.
    pub(crate) fn stored_sessions(&self, storage: &dyn Storage) -> Vec<SessionKey> {
        let mut sessions = BTreeSet::new();
        let stored = storage.activity_sessions();
        sessions.extend(stored);
        let logged = self.logs.keys().cloned();
        sessions.extend(logged);
        let boarded = self.boards.keys().cloned();
        sessions.extend(boarded);
        sessions.into_iter().collect()
    }

    /// A session's prompts, notes, current-task line and shared things, from memory when loaded and from storage otherwise.
    pub(crate) fn writing_of(&self, storage: &dyn Storage, session: &SessionKey) -> SessionWriting {
        let mut written = Vec::new();
        match self.logs.get(session) {
            Some(log) => {
                let page = log.before(None, log.len());
                for entry in &page.entries {
                    if let Some(line) = written_of_entry(entry) {
                        written.push(line);
                    }
                }
            }
            None => {
                let lines = storage.read_log(session);
                for line in lines {
                    // steps and messages are most of a log and are never read, so they are not parsed either
                    let may_be_read = SEARCHED_KINDS.iter().any(|kind| line.contains(kind));
                    if !may_be_read {
                        continue;
                    }
                    let parsed: Result<ActivityEntry, _> = serde_json::from_str(&line);
                    let Ok(entry) = parsed else {
                        continue;
                    };
                    if let Some(found) = written_of_entry(&entry) {
                        written.push(found);
                    }
                }
            }
        }
        let stored_board;
        let board = match self.boards.get(session) {
            Some(board) => board,
            None => {
                let text = storage.read_state(session);
                stored_board = SessionBoard::from_text(text);
                &stored_board
            }
        };
        // Shared is kept newest first
        let oldest_first = board.shared.iter().rev();
        for kept in oldest_first {
            let line = written_of_thing(&kept.thing);
            written.push(line);
        }
        let mut now = None;
        if let Some(line) = &board.now {
            now = Some(line.text.clone());
        }
        let cleared = board.cleared_ms.is_some();
        let cwd = board.cwd.clone();
        SessionWriting {
            written,
            now,
            cleared,
            cwd,
        }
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
        let board = loaded_board(&mut self.boards, storage, session);
        let known_cwd = board.cwd.as_deref() == Some(cwd);
        if !known_cwd {
            board.cwd = Some(cwd.to_string());
            write_board(storage, session, board);
        }
        // a new session hides the last one's now line
        self.board_changed(storage, terminal, current_session, shown_before, out);
        self.reload_if_joined(storage, landing, joined, out);
    }

    pub(crate) fn read_into_activity(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        read: EntryRead,
        now_ms: u64,
    ) -> Vec<Outbound> {
        let Landing {
            terminal, session, ..
        } = landing;
        let mut logged = Vec::new();
        let out = &mut logged;
        let joined = self.history_of(terminal).include(session);
        self.reload_if_joined(storage, landing, joined, out);
        match read {
            EntryRead::Asked { text, turn } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_prompt(text, turn, now_ms)
                });
            }
            EntryRead::MessageIn {
                from, text, turn, ..
            } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_message_in(from, text, turn, now_ms)
                });
            }
            EntryRead::SubagentNamed {
                agent,
                description: Some(description),
                ..
            } => {
                let started = self.subagents.entry(session.clone()).or_default();
                started.insert(agent, description);
            }
            EntryRead::SubagentNamed { .. }
            | EntryRead::SubagentCalled { .. }
            | EntryRead::SubagentBegan { .. }
            | EntryRead::SubagentEnded { .. } => {}
            EntryRead::SubagentReport { agent, text, turn } => {
                let description = self.subagent_description(session, agent);
                let from = Peer {
                    name: Some(description),
                    address: None,
                };
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_message_in(from, text, turn, now_ms)
                });
            }
            EntryRead::BackgroundFinished { what, failed, turn } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_background_finished(what, failed, turn, now_ms)
                });
            }
            EntryRead::SessionNotice { text, turn } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_session_notice(text, turn, now_ms)
                });
            }
            EntryRead::Step { step, context } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_step(step, &context, now_ms)
                });
            }
            EntryRead::MessageOut {
                to, text, context, ..
            } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_message_out(to, text, &context, now_ms)
                });
            }
            EntryRead::Note { text } => {
                self.log_entry(storage, terminal, session, out, |log| {
                    log.append_note(text, now_ms)
                });
            }
            EntryRead::Now { text } => self.set_now(storage, landing, text, out),
            EntryRead::Share {
                kind,
                title,
                target,
                body,
            } => {
                let sharing = Sharing {
                    by: Author::Agent,
                    kind,
                    title,
                    target,
                    body,
                    at_ms: now_ms,
                };
                self.share(storage, landing, sharing, out);
            }
            EntryRead::Found(Found::Thing {
                kind,
                title,
                target,
            }) => {
                let sharing = Sharing {
                    by: Author::App,
                    kind,
                    title,
                    target: Some(target),
                    body: None,
                    at_ms: now_ms,
                };
                self.share(storage, landing, sharing, out);
            }
            EntryRead::Found(Found::PullRequest(seen)) => {
                self.pull_request_seen(storage, landing, seen, now_ms, out);
            }
        }
        logged
    }

    fn history_of(&mut self, terminal: &TerminalId) -> &mut History {
        let entry = self.histories.entry(terminal.clone());
        entry.or_default()
    }

    fn lift_cleared_mark(&mut self, storage: &mut dyn Storage, session: &SessionKey) {
        let board = loaded_board(&mut self.boards, storage, session);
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
        let board = loaded_board(&mut self.boards, storage, &cleared);
        board.cleared_ms = Some(now_ms);
        write_board(storage, &cleared, board);
    }

    // A session that joins with entries already logged changes what the watched terminal holds, so the window is sent it whole.
    fn reload_if_joined(
        &mut self,
        storage: &dyn Storage,
        landing: Landing,
        joined: Joined,
        out: &mut Vec<Outbound>,
    ) {
        let Landing {
            terminal,
            session,
            current: current_session,
        } = landing;
        if joined == Joined::Unchanged || self.watched.as_ref() != Some(terminal) {
            return;
        }
        let log = loaded_log(&mut self.logs, storage, session);
        if log.is_empty() {
            return;
        }
        let loaded = self.loaded(storage, terminal, current_session);
        out.push(Outbound::Activity(loaded));
    }

    fn loaded(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        current_session: Option<&SessionKey>,
    ) -> ActivityEvent {
        let board = self.shown_board(storage, terminal, current_session);
        let page = self.page_of(storage, terminal, None);
        ActivityEvent::Loaded {
            terminal: terminal.clone(),
            entries: page.entries,
            complete: page.complete,
            board,
        }
    }

    fn page_of(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        before: Option<u64>,
    ) -> Page {
        let Some(history) = self.histories.get(terminal) else {
            return Page {
                entries: Vec::new(),
                complete: true,
            };
        };
        let mut before_slot = None;
        if let Some(before) = before {
            let (slot, _) = placed(before);
            before_slot = Some(slot);
        }
        // Read newest first and only until the logs hold more than a page, so a long history costs one page.
        let mut held = 0;
        let mut needed = Vec::new();
        for shown in history.shown().iter().rev() {
            let is_newer = before_slot.is_some_and(|slot| shown.slot > slot);
            if is_newer {
                continue;
            }
            let log = loaded_log(&mut self.logs, storage, &shown.session);
            needed.push(shown);
            let is_cut = before_slot == Some(shown.slot);
            if !is_cut {
                held += log.len();
            }
            if held > PAGE {
                break;
            }
        }
        let mut logs = Vec::new();
        for shown in needed.iter().rev() {
            if let Some(log) = self.logs.get(&shown.session) {
                logs.push((log, shown.slot));
            }
        }
        page_across(&logs, before)
    }

    fn body_of(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        thing: u64,
    ) -> Option<String> {
        let (slot, id) = placed(thing);
        let history = self.histories.get(terminal)?;
        let session = history.session_at(slot)?;
        let board = loaded_board(&mut self.boards, storage, session);
        board.body_of(id)
    }

    fn subagent_description(&self, session: &SessionKey, agent: Option<String>) -> String {
        let Some(agent) = agent else {
            return UNKNOWN_SUBAGENT.to_string();
        };
        let Some(started) = self.subagents.get(session) else {
            return UNKNOWN_SUBAGENT.to_string();
        };
        match started.get(&agent) {
            Some(description) => description.clone(),
            None => UNKNOWN_SUBAGENT.to_string(),
        }
    }

    // The thing goes to the top of Shared and gets a log line of its own; only a note closes the open stretch.
    fn share(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        sharing: Sharing,
        out: &mut Vec<Outbound>,
    ) {
        let Landing {
            terminal,
            session,
            current: current_session,
        } = landing;
        let shown_before = self.watched_board(storage, terminal, current_session);
        let at_ms = sharing.at_ms;
        let board = loaded_board(&mut self.boards, storage, session);
        let thing = board.share(sharing);
        write_board(storage, session, board);
        self.board_changed(storage, terminal, current_session, shown_before, out);
        self.log_shared(storage, terminal, session, thing, at_ms, out);
    }

    // A pull request the agent opened joins Shared with a line in the log; one it merged or closed changes in place.
    fn pull_request_seen(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        seen: PullRequestSeen,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) {
        let Landing {
            terminal,
            session,
            current: current_session,
        } = landing;
        let shown_before = self.watched_board(storage, terminal, current_session);
        let holder = self.pull_request_holder(storage, terminal, session, &seen);
        let board = loaded_board(&mut self.boards, storage, &holder);
        let outcome = board.pull_request_seen(seen, now_ms);
        if outcome == Seen::Nothing {
            return;
        }
        write_board(storage, &holder, board);
        self.board_changed(storage, terminal, current_session, shown_before, out);
        if let Seen::Added(thing) = outcome {
            self.log_shared(storage, terminal, &holder, thing, now_ms, out);
        }
    }

    // The newest session of the terminal whose Shared lists the pull request, which is the copy the panel shows; else the one that saw it.
    fn pull_request_holder(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        seen: &PullRequestSeen,
    ) -> SessionKey {
        let Some(history) = self.histories.get(terminal) else {
            return session.clone();
        };
        for shown in history.shown().iter().rev() {
            let board = loaded_board(&mut self.boards, storage, &shown.session);
            if board.holds_pull_request(seen.url.as_deref(), seen.number) {
                return shown.session.clone();
            }
        }
        session.clone()
    }

    fn log_shared(
        &mut self,
        storage: &mut dyn Storage,
        terminal: &TerminalId,
        session: &SessionKey,
        thing: SharedThing,
        at_ms: u64,
        out: &mut Vec<Outbound>,
    ) {
        let by = thing.by.clone();
        let kind = ActivityKind::Shared {
            thing: thing.id,
            title: thing.title,
        };
        self.log_entry(storage, terminal, session, out, |log| {
            log.append(by, kind, at_ms)
        });
    }

    /// The board Agent Activity shows for a terminal: the current session's now line, and Shared across its history.
    fn shown_board(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        current_session: Option<&SessionKey>,
    ) -> Board {
        let Some(history) = self.histories.get(terminal) else {
            return Board::default();
        };
        for shown in history.shown() {
            loaded_board(&mut self.boards, storage, &shown.session);
        }
        let mut now = None;
        if let Some(current) = current_session
            && history.slot_of(current).is_some()
            && let Some(board) = self.boards.get(current)
            && let Some(line) = &board.now
        {
            now = Some(line.text.clone());
        }
        let mut boards = Vec::new();
        for shown in history.shown() {
            if let Some(board) = self.boards.get(&shown.session) {
                boards.push((board, shown.slot));
            }
        }
        let shared = merged_shared(&boards);
        Board { now, shared }
    }

    // Taken before a change, so `board_changed` can tell whether what the watched terminal shows changed.
    pub(crate) fn watched_board(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        current_session: Option<&SessionKey>,
    ) -> Option<Board> {
        if self.watched.as_ref() != Some(terminal) {
            return None;
        }
        Some(self.shown_board(storage, terminal, current_session))
    }

    // The watched terminal's board goes out whole whenever what it shows changes.
    fn board_changed(
        &mut self,
        storage: &dyn Storage,
        terminal: &TerminalId,
        current_session: Option<&SessionKey>,
        shown_before: Option<Board>,
        out: &mut Vec<Outbound>,
    ) {
        let Some(shown_before) = shown_before else {
            return;
        };
        let board = self.shown_board(storage, terminal, current_session);
        if board == shown_before {
            return;
        }
        let changed = ActivityEvent::BoardChanged {
            terminal: terminal.clone(),
            board,
        };
        out.push(Outbound::Activity(changed));
    }

    fn set_now(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        text: String,
        out: &mut Vec<Outbound>,
    ) {
        let Landing {
            terminal,
            session,
            current: current_session,
        } = landing;
        let shown_before = self.watched_board(storage, terminal, current_session);
        let board = loaded_board(&mut self.boards, storage, session);
        let line = NowLine {
            session_id: session.session_id.clone(),
            text,
        };
        // the same line again changes nothing, so it costs no write
        if board.now.as_ref() == Some(&line) {
            return;
        }
        board.now = Some(line);
        // a failed write leaves the file behind until the next change, which writes it whole
        write_board(storage, session, board);
        self.board_changed(storage, terminal, current_session, shown_before, out);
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
