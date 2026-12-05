//! What an agent's hooks ask the workspace: the context for a session that starts, and a note before it stops.

use taco_agents::harness_of;
use taco_protocol::{HarnessId, TerminalId};

use super::{Workspace, session_key};
use crate::outbound::Outbound;

impl Workspace {
    /// A session of a known agent starting in a terminal the workspace holds: the log marks how it began, and a session
    /// that was just compacted is handed back its now line and its newest notes. None for any other start.
    pub fn session_context(
        &mut self,
        terminal: &TerminalId,
        harness: &HarnessId,
        session_id: &str,
        source: &str,
        now_ms: u64,
    ) -> (Option<String>, Vec<Outbound>) {
        let mut out = Vec::new();
        if !self.holds_known_agent(terminal, harness) {
            return (None, out);
        }
        let Some(known) = harness_of(&harness.0) else {
            return (None, out);
        };
        let started = known.start_source(source);
        let session = session_key(harness, session_id);
        let storage = self.options.storage.as_mut();
        let context = self
            .activity
            .session_context(storage, terminal, &session, started, now_ms, &mut out);
        (context, out)
    }

    /// The ask for a note an agent is about to stop without, when its steps since the last one hold real work.
    /// Asking records nothing: `asked_for_note` does, once the ask has reached the agent.
    pub fn stop_nudge(
        &mut self,
        terminal: &TerminalId,
        harness: &HarnessId,
        session_id: &str,
    ) -> Option<String> {
        if !self.may_ask(terminal, harness, session_id) {
            return None;
        }
        let directory = self.session_directory(terminal);
        let session = session_key(harness, session_id);
        let storage = self.options.storage.as_ref();
        self.activity
            .stop_nudge(storage, &session, directory.as_deref())
    }

    /// The log's record that the app asked the agent for a note, which leaves the stretch for that note.
    pub fn asked_for_note(
        &mut self,
        terminal: &TerminalId,
        harness: &HarnessId,
        session_id: &str,
        now_ms: u64,
    ) -> Vec<Outbound> {
        let mut out = Vec::new();
        if !self.may_ask(terminal, harness, session_id) {
            return out;
        }
        let session = session_key(harness, session_id);
        let storage = self.options.storage.as_mut();
        self.activity
            .asked_for_note(storage, terminal, &session, now_ms, &mut out);
        out
    }

    fn holds_known_agent(&self, terminal: &TerminalId, harness: &HarnessId) -> bool {
        let known = harness_of(&harness.0).is_some();
        known && self.holds(terminal)
    }

    // A known agent in a held terminal, and the terminal's own session; one the workspace never heard start is let
    // through, and an older one that has since been replaced is not.
    fn may_ask(&self, terminal: &TerminalId, harness: &HarnessId, session_id: &str) -> bool {
        if !self.holds_known_agent(terminal, harness) {
            return false;
        }
        let Some(current) = self.sessions.session_of(terminal) else {
            return true;
        };
        current.session_id == session_id
    }

    fn session_directory(&self, terminal: &TerminalId) -> Option<String> {
        let session = self.sessions.session_of(terminal)?;
        Some(session.cwd.clone())
    }
}
