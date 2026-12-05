//! What a lookup searches of a session: its prompts, notes, current-task line and shared things, read from its log and board.

use std::collections::BTreeSet;

use taco_protocol::{ActivityEntry, ActivityKind, LineFrom, SharedTarget, SharedThing};

use super::Activity;
use crate::board::SessionBoard;
use crate::history::SessionKey;
use crate::log::Log;
use crate::lookup::Written;
use crate::storage::Storage;

/// How a stored line of each kind a lookup reads begins its `kind`; a quote inside a text is escaped, so no text holds one.
const SEARCHED_KINDS: [&str; 2] = [r#"{"Asked":"#, r#"{"Note":"#];

/// What a lookup reads of one session.
pub(crate) struct SessionWriting {
    pub written: Vec<Written>,
    pub now: Option<String>,
    pub cleared: bool,
    pub cwd: Option<String>,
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

fn written_in_loaded(log: &Log) -> Vec<Written> {
    let mut written = Vec::new();
    let page = log.before(None, log.len());
    for entry in &page.entries {
        if let Some(line) = written_of_entry(entry) {
            written.push(line);
        }
    }
    written
}

fn written_in_stored(lines: &[String]) -> Vec<Written> {
    let mut written = Vec::new();
    for line in lines {
        // steps and messages are most of a log and are never read, so they are not parsed either
        let may_be_read = SEARCHED_KINDS.iter().any(|kind| line.contains(kind));
        if !may_be_read {
            continue;
        }
        let parsed: Result<ActivityEntry, _> = serde_json::from_str(line);
        let Ok(entry) = parsed else {
            continue;
        };
        if let Some(found) = written_of_entry(&entry) {
            written.push(found);
        }
    }
    written
}

impl Activity {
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
        let mut written = self.written_in_log(storage, session);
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

    fn written_in_log(&self, storage: &dyn Storage, session: &SessionKey) -> Vec<Written> {
        match self.logs.get(session) {
            Some(log) => written_in_loaded(log),
            None => {
                let lines = storage.read_log(session);
                written_in_stored(&lines)
            }
        }
    }
}
