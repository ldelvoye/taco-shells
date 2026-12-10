//! What an agent's hooks read, written into its session's log and board.

use taco_agents::{EntryRead, Found, PullRequestSeen};
use taco_protocol::{ActivityKind, Author, Peer, SharedThing, TerminalId};

use super::{Activity, Landing, loaded_board, write_board};
use crate::board::{NowLine, Seen, Sharing};
use crate::history::SessionKey;
use crate::outbound::Outbound;
use crate::storage::Storage;

const UNKNOWN_SUBAGENT: &str = "subagent";

impl Activity {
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
            EntryRead::Found(found) => self.app_found(storage, landing, found, now_ms, out),
        }
        logged
    }

    fn app_found(
        &mut self,
        storage: &mut dyn Storage,
        landing: Landing,
        found: Found,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) {
        match found {
            Found::Thing {
                kind,
                title,
                target,
            } => {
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
            Found::PullRequest(seen) => {
                self.pull_request_seen(storage, landing, seen, now_ms, out);
            }
        }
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
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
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
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, &holder);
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
            let board = loaded_board(
                &mut self.boards,
                &mut self.newer_states,
                storage,
                &shown.session,
            );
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
        let board = loaded_board(&mut self.boards, &mut self.newer_states, storage, session);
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
}
