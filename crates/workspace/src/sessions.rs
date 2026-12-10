use std::collections::{BTreeMap, BTreeSet};

use taco_protocol::{HarnessId, TerminalId};

/// How long a restored session waits for its agent's start before it is forgotten, or kept unheard while a program holds its terminal.
pub const PROVISIONAL_MS: u64 = 60_000;

// An agent killed without its end hook leaves its session behind, so the oldest go past this many.
const MAX_SESSIONS_PER_TERMINAL: usize = 16;

/// An agent session a terminal can resume: which agent, its id, and the directory it runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSession {
    pub harness: HarnessId,
    pub session_id: String,
    pub cwd: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// The agent has reported this session's start.
    Confirmed,
    /// A restored session, seeded at `since`, whose agent has not reported yet.
    Waiting { since: u64 },
    /// A restored session whose wait ran out while a program held its terminal; kept until the shell has its prompt back.
    Unheard,
}

#[derive(Clone, Debug)]
struct Entry {
    session: AgentSession,
    standing: Standing,
}

/// The agent sessions each terminal has run, newest last; the newest is the one it resumes or forks.
#[derive(Default)]
pub struct AgentSessions {
    by_terminal: BTreeMap<TerminalId, Vec<Entry>>,
    frozen: bool,
}

impl AgentSessions {
    pub fn record_start(&mut self, terminal: &TerminalId, session: AgentSession) {
        if self.frozen {
            return;
        }
        let entries = self.by_terminal.entry(terminal.clone()).or_default();
        let mut known = entries.iter_mut();
        let existing = known.find(|entry| {
            entry.session.harness == session.harness
                && entry.session.session_id == session.session_id
        });
        if let Some(entry) = existing {
            entry.standing = Standing::Confirmed;
            return;
        }
        let entry = Entry {
            session,
            standing: Standing::Confirmed,
        };
        push_capped(entries, entry);
    }

    pub fn record_end(&mut self, terminal: &TerminalId, harness: &HarnessId, session_id: &str) {
        if self.frozen {
            return;
        }
        let Some(entries) = self.by_terminal.get_mut(terminal) else {
            return;
        };
        entries.retain(|entry| {
            !(entry.session.harness == *harness && entry.session.session_id == session_id)
        });
        if entries.is_empty() {
            self.by_terminal.remove(terminal);
        }
    }

    /// A restored session, waiting up to `PROVISIONAL_MS` for its agent's start.
    pub fn seed(&mut self, terminal: &TerminalId, session: AgentSession, now_ms: u64) {
        if self.frozen {
            return;
        }
        let entries = self.by_terminal.entry(terminal.clone()).or_default();
        let entry = Entry {
            session,
            standing: Standing::Waiting { since: now_ms },
        };
        push_capped(entries, entry);
    }

    /// The newest session; an older one may belong to an agent that died without its end hook.
    pub fn session_of(&self, terminal: &TerminalId) -> Option<&AgentSession> {
        let entries = self.by_terminal.get(terminal)?;
        let newest = entries.last()?;
        Some(&newest.session)
    }

    /// The session a terminal's agent is running: its newest, once a start has confirmed it.
    pub fn running_in(&self, terminal: &TerminalId) -> Option<&AgentSession> {
        let entries = self.by_terminal.get(terminal)?;
        let newest = entries.last()?;
        if newest.standing != Standing::Confirmed {
            return None;
        }
        Some(&newest.session)
    }

    pub fn forget(&mut self, terminal: &TerminalId) {
        if self.frozen {
            return;
        }
        self.by_terminal.remove(terminal);
    }

    /// When the first restored session still waiting for its start is due to be settled.
    pub fn next_expiry(&self) -> Option<u64> {
        let entries = self.by_terminal.values().flatten();
        let seeded = entries.filter_map(|entry| match entry.standing {
            Standing::Waiting { since } => Some(since),
            Standing::Confirmed | Standing::Unheard => None,
        });
        let earliest = seeded.min()?;
        Some(earliest + PROVISIONAL_MS + 1)
    }

    /// Settles the restored sessions whose wait ran out: the newest of a terminal a program holds is kept as unheard, the rest are forgotten. Says whether any were forgotten.
    pub fn settle_expired(&mut self, now_ms: u64, busy: &BTreeSet<TerminalId>) -> bool {
        if self.frozen {
            return false;
        }
        let before = self.count();
        for (terminal, entries) in self.by_terminal.iter_mut() {
            let held = busy.contains(terminal);
            if held
                && let Some(newest) = entries.last_mut()
                && has_expired(newest, now_ms)
            {
                newest.standing = Standing::Unheard;
            }
            entries.retain(|entry| !has_expired(entry, now_ms));
        }
        self.by_terminal.retain(|_, entries| !entries.is_empty());
        self.count() != before
    }

    /// Forgets a terminal's unheard sessions, once its shell has the prompt back. Says whether it forgot any.
    pub fn forget_unheard(&mut self, terminal: &TerminalId) -> bool {
        if self.frozen {
            return false;
        }
        let Some(entries) = self.by_terminal.get_mut(terminal) else {
            return false;
        };
        let before = entries.len();
        entries.retain(|entry| entry.standing != Standing::Unheard);
        let forgot = entries.len() != before;
        if entries.is_empty() {
            self.by_terminal.remove(terminal);
        }
        forgot
    }

    fn count(&self) -> usize {
        self.by_terminal.values().map(Vec::len).sum()
    }

    /// Nothing changes after this: what is saved has to stay as the terminals were.
    pub fn freeze(&mut self) {
        self.frozen = true;
    }
}

fn has_expired(entry: &Entry, now_ms: u64) -> bool {
    match entry.standing {
        Standing::Waiting { since } => now_ms.saturating_sub(since) > PROVISIONAL_MS,
        Standing::Confirmed | Standing::Unheard => false,
    }
}

fn push_capped(entries: &mut Vec<Entry>, entry: Entry) {
    entries.push(entry);
    if entries.len() > MAX_SESSIONS_PER_TERMINAL {
        entries.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> AgentSession {
        AgentSession {
            harness: HarnessId("claude".into()),
            session_id: id.into(),
            cwd: "/tmp".into(),
        }
    }

    fn resumed(sessions: &AgentSessions, terminal: &TerminalId) -> Option<String> {
        let found = sessions.session_of(terminal)?;
        Some(found.session_id.clone())
    }

    #[test]
    fn a_terminal_resumes_its_newest_session_through_clear_expiry_and_freeze() {
        let terminal = TerminalId("t".into());
        let claude = HarnessId("claude".into());
        let mut sessions = AgentSessions::default();

        sessions.record_start(&terminal, session("old"));
        sessions.record_start(&terminal, session("new"));
        sessions.record_start(&terminal, session("old"));
        assert_eq!(resumed(&sessions, &terminal).as_deref(), Some("new"));
        sessions.record_end(&terminal, &claude, "new");
        assert_eq!(resumed(&sessions, &terminal).as_deref(), Some("old"));

        // /clear ends one session and starts another, in either order
        sessions.record_start(&terminal, session("cleared"));
        sessions.record_end(&terminal, &claude, "old");
        assert_eq!(resumed(&sessions, &terminal).as_deref(), Some("cleared"));
        sessions.record_end(&terminal, &claude, "cleared");
        sessions.record_start(&terminal, session("after"));
        assert_eq!(resumed(&sessions, &terminal).as_deref(), Some("after"));

        let restored = TerminalId("r".into());
        sessions.seed(&restored, session("kept"), 0);
        sessions.record_start(&restored, session("kept"));
        let never_started = TerminalId("n".into());
        sessions.seed(&never_started, session("lost"), 0);
        let idle = BTreeSet::new();
        sessions.settle_expired(PROVISIONAL_MS, &idle);
        assert_eq!(resumed(&sessions, &never_started).as_deref(), Some("lost"));
        sessions.settle_expired(PROVISIONAL_MS + 1, &idle);
        assert_eq!(resumed(&sessions, &restored).as_deref(), Some("kept"));
        assert_eq!(resumed(&sessions, &never_started), None);

        let silent = TerminalId("s".into());
        let busy = BTreeSet::from([silent.clone()]);
        sessions.seed(&silent, session("quiet"), 0);
        assert!(!sessions.settle_expired(PROVISIONAL_MS + 1, &busy));
        assert_eq!(resumed(&sessions, &silent).as_deref(), Some("quiet"));
        assert_eq!(sessions.next_expiry(), None);
        assert_eq!(sessions.running_in(&silent), None);
        assert!(sessions.forget_unheard(&silent));
        assert_eq!(resumed(&sessions, &silent), None);

        sessions.seed(&silent, session("late"), 0);
        sessions.settle_expired(PROVISIONAL_MS + 1, &busy);
        sessions.record_start(&silent, session("late"));
        assert!(!sessions.forget_unheard(&silent));
        assert_eq!(resumed(&sessions, &silent).as_deref(), Some("late"));
        sessions.forget(&silent);

        sessions.seed(&silent, session("older"), 0);
        sessions.record_start(&silent, session("newer"));
        assert!(sessions.settle_expired(PROVISIONAL_MS + 1, &busy));
        assert_eq!(resumed(&sessions, &silent).as_deref(), Some("newer"));
        sessions.forget(&silent);

        let seeded_late = TerminalId("late".into());
        sessions.seed(&seeded_late, session("waiting"), PROVISIONAL_MS);
        assert_eq!(sessions.next_expiry(), Some(2 * PROVISIONAL_MS + 1));
        let frozen_silent = TerminalId("fs".into());
        sessions.seed(&frozen_silent, session("unheard"), 0);
        sessions.settle_expired(PROVISIONAL_MS + 1, &BTreeSet::from([frozen_silent.clone()]));
        sessions.freeze();
        sessions.settle_expired(10 * PROVISIONAL_MS, &idle);
        assert!(!sessions.forget_unheard(&frozen_silent));
        assert_eq!(
            resumed(&sessions, &frozen_silent).as_deref(),
            Some("unheard")
        );
        assert_eq!(resumed(&sessions, &seeded_late).as_deref(), Some("waiting"));
        sessions.forget(&terminal);
        sessions.record_end(&restored, &claude, "kept");
        assert_eq!(resumed(&sessions, &terminal).as_deref(), Some("after"));
        assert_eq!(resumed(&sessions, &restored).as_deref(), Some("kept"));
    }
}
