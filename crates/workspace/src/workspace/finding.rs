//! The lookup an agent asks for: which sessions it reads, and what it reads of each.

use std::collections::{BTreeMap, BTreeSet};

use taco_protocol::{
    FindAnswer, FindAsk, FoundPlace, FoundSession, LineFrom, SessionState, TerminalId,
};
use taco_rules::locate_row;

use super::{Workspace, session_key};
use crate::history::SessionKey;
use crate::lookup::{ReadSession, SHORT_SEARCH, Written, may_read, search, topics};

impl Workspace {
    /// The lookup's answer for the agent in terminal `you`, or for one outside the window.
    pub fn find(&self, you: Option<&TerminalId>, ask: FindAsk) -> FindAnswer {
        match ask {
            FindAsk::Search { text } => {
                let needle = text.trim();
                let length = needle.chars().count();
                if length < 2 {
                    return FindAnswer::Refused(SHORT_SEARCH.to_string());
                }
                let read = self.read_for_lookup(you);
                let found = search(read, needle);
                FindAnswer::Search(found)
            }
            FindAsk::Topics { text } => {
                let mut wanted = None;
                if let Some(text) = &text {
                    wanted = Some(text.trim());
                }
                let read = self.read_for_lookup(you);
                let found = topics(read, wanted);
                FindAnswer::Topics(found)
            }
        }
    }

    fn read_for_lookup(&self, you: Option<&TerminalId>) -> Vec<ReadSession> {
        // the asker's own prompt usually holds the text it is looking for
        let mut asker = None;
        if let Some(you) = you
            && let Some(session) = self.sessions.running_in(you)
        {
            asker = Some(session_key(&session.harness, &session.session_id));
        }
        let (newest_of, running) = self.placed_sessions();

        let storage = self.options.storage.as_ref();
        let mut sessions = BTreeSet::new();
        let stored = self.activity.stored_sessions(storage);
        sessions.extend(stored);
        let placed = newest_of.keys().cloned();
        sessions.extend(placed);
        let mut read = Vec::new();
        for session in sessions {
            if asker.as_ref() == Some(&session) {
                continue;
            }
            let terminal = newest_of.get(&session);
            if !may_read(you, &session, terminal) {
                continue;
            }
            let is_running = running.contains(&session);
            let read_one = self.read_session(&session, terminal, is_running);
            read.push(read_one);
        }
        read
    }

    fn read_session(
        &self,
        session: &SessionKey,
        terminal: Option<&TerminalId>,
        is_running: bool,
    ) -> ReadSession {
        let storage = self.options.storage.as_ref();
        let writing = self.activity.writing_of(storage, session);
        let state = match (writing.cleared, is_running) {
            (true, _) => SessionState::Cleared,
            (false, true) => SessionState::Running,
            (false, false) => SessionState::Stopped,
        };
        let mut written = writing.written;
        let mut now = None;
        if is_running && let Some(line) = writing.now {
            let task = Written {
                at_ms: None,
                from: LineFrom::Now,
                text: line.clone(),
            };
            written.push(task);
            now = Some(line);
        }
        let mut place = None;
        if let Some(terminal) = terminal {
            place = self.place_of(terminal);
        }
        if let Some(found_place) = &place
            && !found_place.row.is_empty()
        {
            let row_name = Written {
                at_ms: None,
                from: LineFrom::RowName,
                text: found_place.row.clone(),
            };
            written.push(row_name);
        }
        let found = FoundSession {
            harness: session.harness.clone(),
            session_id: session.session_id.clone(),
            state,
            now,
            cwd: writing.cwd,
            place,
            reach: None,
            lines: Vec::new(),
            more_lines: 0,
        };
        ReadSession { found, written }
    }

    // An open terminal places the newest session it shows, and its agent runs that one or none: an older
    // session left in its resume list is not running.
    fn placed_sessions(&self) -> (BTreeMap<SessionKey, TerminalId>, BTreeSet<SessionKey>) {
        let mut newest_of = BTreeMap::new();
        let mut running = BTreeSet::new();
        let open = self.open_terminals();
        let histories = self.activity.histories();
        for terminal in open {
            let Some(history) = histories.get(&terminal) else {
                continue;
            };
            let Some(newest) = history.last() else {
                continue;
            };
            let is_running = match self.sessions.running_in(&terminal) {
                Some(session) => {
                    let running_key = session_key(&session.harness, &session.session_id);
                    running_key == newest.session
                }
                None => false,
            };
            if is_running {
                running.insert(newest.session.clone());
            }
            newest_of.insert(newest.session.clone(), terminal);
        }
        (newest_of, running)
    }

    fn place_of(&self, terminal: &TerminalId) -> Option<FoundPlace> {
        let arrangement = self.arrangement.as_ref()?;
        let index = locate_row(arrangement, terminal)?;
        let row = &arrangement.rows[index];
        let mut tab_group = None;
        if let Some(group) = &row.tab_group {
            let mut groups = arrangement.tab_groups.iter();
            let found = groups.find(|candidate| candidate.id == *group);
            if let Some(found) = found {
                tab_group = Some(found.name.clone());
            }
        }
        let place = FoundPlace {
            row: row.title.clone(),
            tab_group,
        };
        Some(place)
    }
}
