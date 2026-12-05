//! Deleting the logs of sessions last written long ago.

use std::collections::BTreeSet;

use taco_protocol::TerminalId;

use super::Activity;
use crate::history::SessionKey;
use crate::storage::Storage;

/// How long a session's log is kept after its last write.
pub(crate) const KEPT_LOG_MS: u64 = 30 * 24 * 60 * 60 * 1000;

fn delete_expired(
    storage: &mut dyn Storage,
    newest: &BTreeSet<SessionKey>,
    now_ms: u64,
) -> Vec<SessionKey> {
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
    deleted
}

impl Activity {
    /// Deletes every session written longer ago than `KEPT_LOG_MS` that is not the newest of a terminal in `open`; says whether any history changed.
    pub(crate) fn sweep(
        &mut self,
        storage: &mut dyn Storage,
        open: &[TerminalId],
        now_ms: u64,
    ) -> bool {
        let newest = self.newest_of(open);
        let deleted = delete_expired(storage, &newest, now_ms);
        self.forget(&deleted)
    }

    fn newest_of(&self, open: &[TerminalId]) -> BTreeSet<SessionKey> {
        let mut newest = BTreeSet::new();
        for terminal in open {
            let Some(history) = self.histories.get(terminal) else {
                continue;
            };
            if let Some(last) = history.last() {
                newest.insert(last.session.clone());
            }
        }
        newest
    }

    fn forget(&mut self, deleted: &[SessionKey]) -> bool {
        let mut changed = false;
        for session in deleted {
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
}
