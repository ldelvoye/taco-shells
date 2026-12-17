//! What an agent's hooks report to the workspace: a session starting and ending, its state, and what it did.

use taco_agents::harness_of;
use taco_protocol::{AgentSignal, HarnessId, HookCall, TerminalId};
use taco_rules::selected_terminal;

use super::{Workspace, session_key};
use crate::activity::Landing;
use crate::agent_map::Change;
use crate::history::SessionKey;
use crate::outbound::Outbound;
use crate::rows::{Signalled, apply_question, apply_signal};
use crate::sessions::AgentSession;

impl Workspace {
    pub(super) fn apply_hook(
        &mut self,
        terminal: &TerminalId,
        call: HookCall,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) -> Change {
        match call {
            HookCall::AgentStart {
                harness,
                session_id,
                cwd,
                has_conversation,
            } => {
                let session = AgentSession {
                    harness,
                    session_id,
                    cwd,
                };
                self.agent_started(terminal, session, has_conversation, now_ms, out)
            }
            HookCall::AgentEnd {
                harness,
                session_id,
            } => {
                self.sessions.record_end(terminal, &harness, &session_id);
                self.signal(terminal, &harness, &session_id, AgentSignal::End, now_ms);
                self.agent_map.session_ended(terminal, now_ms)
            }
            HookCall::AgentState {
                harness,
                session_id,
                signal,
            } => {
                self.reclaim_row(terminal, &harness, &session_id, now_ms);
                self.signal(terminal, &harness, &session_id, signal, now_ms);
                Change::None
            }
            HookCall::AgentHook {
                harness,
                session_id,
                event,
                payload,
            } => {
                let key = session_key(&harness, &session_id);
                self.agent_hook(terminal, &key, &event, &payload, now_ms, out)
            }
        }
    }

    fn agent_started(
        &mut self,
        terminal: &TerminalId,
        session: AgentSession,
        has_conversation: bool,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) -> Change {
        let key = session_key(&session.harness, &session.session_id);
        let cwd = session.cwd.clone();
        let session_before = self.current_session(terminal);
        let storage = self.options.storage.as_ref();
        let shown_before = self
            .activity
            .watched_board(storage, terminal, session_before.as_ref());
        self.sessions.record_start(terminal, session);
        let session_after = self.current_session(terminal);
        let storage = self.options.storage.as_mut();
        let landing = Landing {
            terminal,
            session: &key,
            current: session_after.as_ref(),
        };
        self.activity
            .agent_started(storage, landing, &cwd, shown_before, out);
        let mut signal = AgentSignal::Start;
        if has_conversation {
            signal = AgentSignal::Resume;
        }
        self.signal(terminal, &key.harness, &key.session_id, signal, now_ms);
        let replaced = session_before.is_some_and(|before| before.session_id != key.session_id);
        if !replaced {
            return Change::None;
        }
        self.agent_map.session_ended(terminal, now_ms)
    }

    fn agent_hook(
        &mut self,
        terminal: &TerminalId,
        key: &SessionKey,
        event: &str,
        payload: &str,
        now_ms: u64,
        out: &mut Vec<Outbound>,
    ) -> Change {
        let Some(agent) = harness_of(&key.harness.0) else {
            return Change::None;
        };
        if let Some(question) = agent.question_of(event, payload) {
            self.reclaim_row(terminal, &key.harness, &key.session_id, now_ms);
            apply_question(&mut self.rows, terminal, &key.session_id, question);
        }
        let reads = agent.entries_of(event, payload);
        let current_session = self.current_session(terminal);
        let mut change = Change::None;
        for read in reads {
            let seen = self.agent_map.read(terminal, &read, now_ms);
            change = change.max(seen);
            let storage = self.options.storage.as_mut();
            let landing = Landing {
                terminal,
                session: key,
                current: current_session.as_ref(),
            };
            let logged = self
                .activity
                .read_into_activity(storage, landing, read, now_ms);
            out.extend(logged);
        }
        change
    }

    // A suspended session can resume after a different program took its row and exited.
    fn reclaim_row(
        &mut self,
        terminal: &TerminalId,
        harness: &HarnessId,
        session_id: &str,
        now_ms: u64,
    ) {
        if self.rows.contains_key(terminal) {
            return;
        }
        let Some(session) = self.sessions.running_in(terminal) else {
            return;
        };
        if session.harness == *harness && session.session_id == session_id {
            self.signal(terminal, harness, session_id, AgentSignal::Resume, now_ms);
        }
    }

    fn signal(
        &mut self,
        terminal: &TerminalId,
        harness: &HarnessId,
        session_id: &str,
        signal: AgentSignal,
        now_ms: u64,
    ) {
        let selected = selected_terminal(self.arrangement.as_ref());
        let on_screen = selected == Some(terminal);
        let signalled = Signalled {
            terminal,
            harness,
            session_id,
            signal,
            on_screen,
            now_ms,
        };
        apply_signal(&mut self.rows, signalled);
        if signal == AgentSignal::Start || signal == AgentSignal::Resume {
            self.read_title(terminal, now_ms);
        }
    }
}
