//! What the window's Agent Activity panel is sent: a terminal's entries, its older pages and its board.

use taco_protocol::{ActivityEvent, ActivityRequest, Board, TerminalId};

use super::{Activity, Landing, loaded_board, loaded_log};
use crate::board::merged_shared;
use crate::history::{Joined, SessionKey, page_across, placed};
use crate::log::{PAGE, Page};
use crate::outbound::Outbound;
use crate::storage::Storage;

impl Activity {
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

    // A session that joins with entries already logged changes what the watched terminal holds, so the window is sent it whole.
    pub(super) fn reload_if_joined(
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
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
        board.body_of(id)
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
            loaded_board(
                &mut self.boards,
                &mut self.newer_states,
                storage,
                &shown.session,
            );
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
    pub(super) fn board_changed(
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
}
