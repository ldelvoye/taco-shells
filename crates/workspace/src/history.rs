use taco_protocol::{ActivityEntry, ActivityKind, HarnessId, SharedThing};

use crate::log::{Log, PAGE, Page};

/// How many numbers a slot spans. A log numbers its entries from 0 and stays below this; the window is sent shown numbers,
/// `slot * SLOT_SPAN + number`, so the sessions of one terminal never share one.
pub const SLOT_SPAN: u64 = 1 << 40;

/// The largest slot a history holds: one more still fits a shown number in 64 bits.
pub const MAX_SLOT: u32 = (1 << 24) - 2;

/// One agent session: the agent, and the id that agent gave it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionKey {
    pub harness: HarnessId,
    pub session_id: String,
}

/// A session a terminal has shown, and the slot its entries are numbered under there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub session: SessionKey,
    pub slot: u32,
}

/// What a session joining a history did to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    Unchanged,
    Added,
    Moved,
}

/// The sessions one terminal has shown, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    shown: Vec<Shown>,
}

impl History {
    pub fn from_shown(shown: Vec<Shown>) -> History {
        let mut history = History::default();
        for entry in shown {
            history.forget(&entry.session);
            history.shown.push(entry);
        }
        history
    }

    pub fn shown(&self) -> &[Shown] {
        &self.shown
    }

    pub fn last(&self) -> Option<&Shown> {
        self.shown.last()
    }

    pub fn slot_of(&self, session: &SessionKey) -> Option<u32> {
        let mut shown = self.shown.iter();
        let found = shown.find(|shown| shown.session == *session)?;
        Some(found.slot)
    }

    pub fn session_at(&self, slot: u32) -> Option<&SessionKey> {
        let mut shown = self.shown.iter();
        let found = shown.find(|shown| shown.slot == slot)?;
        Some(&found.session)
    }

    /// The session shown just before this one.
    pub fn before(&self, session: &SessionKey) -> Option<&Shown> {
        let mut shown = self.shown.iter();
        let index = shown.position(|shown| shown.session == *session)?;
        let previous = index.checked_sub(1)?;
        self.shown.get(previous)
    }

    /// A session starting: unless it is the last one already, it becomes the last under a new slot, leaving any earlier place.
    pub fn start(&mut self, session: &SessionKey) -> Joined {
        let is_last = self.last().is_some_and(|last| last.session == *session);
        if is_last {
            return Joined::Unchanged;
        }
        let held = self.slot_of(session).is_some();
        let slot = self.next_slot();
        self.forget(session);
        self.push(session, slot);
        if held {
            return Joined::Moved;
        }
        Joined::Added
    }

    /// A session heard from: it joins at the end only when the history does not hold it.
    pub fn include(&mut self, session: &SessionKey) -> Joined {
        if self.slot_of(session).is_some() {
            return Joined::Unchanged;
        }
        let slot = self.next_slot();
        self.push(session, slot);
        Joined::Added
    }

    pub fn forget(&mut self, session: &SessionKey) {
        self.shown.retain(|shown| shown.session != *session);
    }

    fn next_slot(&self) -> u32 {
        let slots = self.shown.iter().map(|shown| shown.slot);
        match slots.max() {
            Some(largest) => largest + 1,
            None => 0,
        }
    }

    fn push(&mut self, session: &SessionKey, slot: u32) {
        let shown = Shown {
            session: session.clone(),
            slot,
        };
        self.shown.push(shown);
    }
}

pub fn shown_number(slot: u32, number: u64) -> u64 {
    let base = u64::from(slot) * SLOT_SPAN;
    base + number
}

/// The slot and the log's own number that a shown number holds.
pub fn placed(shown: u64) -> (u32, u64) {
    let slot = shown / SLOT_SPAN;
    let number = shown % SLOT_SPAN;
    (slot as u32, number)
}

/// The entry as its terminal shows it: its seq, its stretch and a shared line's thing under the slot.
pub fn shown_entry(entry: ActivityEntry, slot: u32) -> ActivityEntry {
    let mut shown = entry;
    shown.seq = shown_number(slot, shown.seq);
    match &mut shown.kind {
        ActivityKind::Step { stretch, .. } | ActivityKind::MessageOut { stretch, .. } => {
            *stretch = shown_number(slot, *stretch);
        }
        ActivityKind::Note {
            stretch: Some(stretch),
            ..
        } => {
            *stretch = shown_number(slot, *stretch);
        }
        ActivityKind::Shared { thing, .. } => {
            *thing = shown_number(slot, *thing);
        }
        _ => {}
    }
    shown
}

pub fn shown_thing(thing: SharedThing, slot: u32) -> SharedThing {
    let mut shown = thing;
    shown.id = shown_number(slot, shown.id);
    shown
}

/// A page of a terminal's entries across its sessions' logs, given oldest session first: shown entries, oldest first,
/// ending before the shown number `before` or at the newest.
pub fn page_across(logs: &[(&Log, u32)], before: Option<u64>) -> Page {
    let mut placed_before = None;
    if let Some(before) = before {
        placed_before = Some(placed(before));
    }
    let mut pages_newest_first = Vec::new();
    let mut room = PAGE;
    let mut complete = true;
    for (log, slot) in logs.iter().rev() {
        let mut until = None;
        if let Some((before_slot, before_number)) = placed_before {
            if *slot > before_slot {
                continue;
            }
            if *slot == before_slot {
                until = Some(before_number);
            }
        }
        let page = log.before(until, room);
        room -= page.entries.len();
        let shown = page
            .entries
            .into_iter()
            .map(|entry| shown_entry(entry, *slot));
        let entries: Vec<ActivityEntry> = shown.collect();
        pages_newest_first.push(entries);
        if !page.complete {
            complete = false;
            break;
        }
    }
    let mut entries = Vec::new();
    for page in pages_newest_first.into_iter().rev() {
        entries.extend(page);
    }
    Page { entries, complete }
}

#[cfg(test)]
mod tests {
    use taco_protocol::{Author, SharedTarget, Step};

    use super::*;

    fn key(id: &str) -> SessionKey {
        SessionKey {
            harness: HarnessId("claude".into()),
            session_id: id.into(),
        }
    }

    fn entry(seq: u64, kind: ActivityKind) -> ActivityEntry {
        ActivityEntry {
            seq,
            at_ms: 0,
            author: Author::App,
            kind,
        }
    }

    fn prompts(count: usize) -> Log {
        let mut log = Log::default();
        for index in 0..count {
            let asked = ActivityKind::Asked {
                text: index.to_string(),
            };
            log.append(Author::User, asked, 0);
        }
        log
    }

    #[test]
    fn starting_a_session_again_moves_it_to_the_end_under_a_new_slot() {
        let mut history = History::default();
        assert_eq!(history.start(&key("a")), Joined::Added);
        assert_eq!(history.start(&key("b")), Joined::Added);
        assert_eq!(history.start(&key("b")), Joined::Unchanged);
        assert_eq!(history.include(&key("a")), Joined::Unchanged);
        assert_eq!(history.start(&key("a")), Joined::Moved);
        let slots: Vec<(&str, u32)> = history
            .shown()
            .iter()
            .map(|shown| (shown.session.session_id.as_str(), shown.slot))
            .collect();
        assert_eq!(slots, [("b", 1), ("a", 2)]);
        assert_eq!(history.include(&key("c")), Joined::Added);
        assert_eq!(history.before(&key("c")).map(|shown| shown.slot), Some(2));
    }

    #[test]
    fn a_later_sessions_entries_are_numbered_after_an_earlier_ones_and_a_note_keeps_its_steps() {
        let base = SLOT_SPAN * 2;
        let ran = Step::Did {
            tool: "Bash".into(),
            summary: "cargo test".into(),
            failed: None,
        };
        let stepped = ActivityKind::Step {
            stretch: 5,
            step: ran,
        };
        let noted = ActivityKind::Note {
            text: "Found it".into(),
            stretch: Some(5),
        };
        let shared_line = ActivityKind::Shared {
            thing: 3,
            title: "Plan".into(),
        };
        let logged_step = entry(7, stepped);
        let logged_note = entry(8, noted);
        let logged_share = entry(9, shared_line);
        let step = shown_entry(logged_step, 2);
        let note = shown_entry(logged_note, 2);
        let shared = shown_entry(logged_share, 2);

        assert_eq!(step.seq, base + 7);
        assert!(matches!(step.kind, ActivityKind::Step { stretch, .. } if stretch == base + 5));
        assert!(
            matches!(note.kind, ActivityKind::Note { stretch: Some(stretch), .. } if stretch == base + 5),
            "the note still names its steps' stretch"
        );
        assert!(matches!(shared.kind, ActivityKind::Shared { thing, .. } if thing == base + 3));
        assert_eq!(placed(step.seq), (2, 7));

        let thing = SharedThing {
            id: 3,
            at_ms: 0,
            by: Author::Agent,
            kind: "Plan".into(),
            title: "Plan".into(),
            target: SharedTarget::Text { characters: 0 },
        };
        let shown = shown_thing(thing, 2);
        assert_eq!(shown.id, base + 3);
    }

    #[test]
    fn a_page_runs_back_from_one_session_into_the_one_before() {
        let a = prompts(150);
        let b = prompts(100);
        let logs = [(&a, 0), (&b, 1)];

        let newest = page_across(&logs, None);
        let first = newest.entries[0].seq;
        let last = newest.entries[PAGE - 1].seq;
        assert_eq!(newest.entries.len(), PAGE);
        assert_eq!((first, last), (shown_number(0, 50), shown_number(1, 99)));
        assert!(!newest.complete);

        let older = page_across(&logs, Some(first));
        let numbers: Vec<u64> = older.entries.iter().map(|entry| entry.seq).collect();
        let expected: Vec<u64> = (0..50).collect();
        assert_eq!(numbers, expected);
        assert!(older.complete);
    }
}
