use std::collections::BTreeMap;
use std::fs::{self, DirEntry, File};
use std::io::Read;
use std::path::Path;

use taco_agents::{Harness, LiveSession};

use crate::agent_flow::agent_directory_of;

const MAX_LIVE_FILE_BYTES: u64 = 64 * 1024;
const LIVE_FILE_EXTENSION: &str = "json";

fn live_file_text(entry: &DirEntry) -> Option<String> {
    let file_type = entry.file_type().ok()?;
    if !file_type.is_file() {
        return None;
    }
    let path = entry.path();
    let extension = path.extension()?;
    if extension != LIVE_FILE_EXTENSION {
        return None;
    }
    let file = File::open(&path).ok()?;
    // one byte past the cap tells a file that is too large from one that just fits
    let mut limited = file.take(MAX_LIVE_FILE_BYTES + 1);
    let mut text = String::new();
    limited.read_to_string(&mut text).ok()?;
    let length = text.len() as u64;
    if length > MAX_LIVE_FILE_BYTES {
        return None;
    }
    Some(text)
}

// A process that died can leave its file behind, so of two files for one session the later start wins;
// one with no start time loses to any that has one.
fn keep_latest(latest: &mut BTreeMap<String, LiveSession>, session: LiveSession) {
    let kept = latest.get(&session.session_id);
    if let Some(kept) = kept
        && kept.started_ms >= session.started_ms
    {
        return;
    }
    let session_id = session.session_id.clone();
    latest.insert(session_id, session);
}

/// The sessions an agent lists as running right now, one per session id: the one that started last.
pub fn live_sessions(
    harness: &Harness,
    env: &dyn Fn(&str) -> Option<String>,
    home: &Path,
) -> Vec<LiveSession> {
    let Some(setup) = harness.setup() else {
        return Vec::new();
    };
    let Some(live) = harness.live_sessions() else {
        return Vec::new();
    };
    let agent_directory = agent_directory_of(setup, env, home);
    let folder = agent_directory.join(live.folder);
    let Ok(entries) = fs::read_dir(&folder) else {
        return Vec::new();
    };

    let mut latest = BTreeMap::new();
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let Some(text) = live_file_text(&entry) else {
            continue;
        };
        let Some(session) = (live.reader)(&text) else {
            continue;
        };
        keep_latest(&mut latest, session);
    }
    latest.into_values().collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use taco_agents::CLAUDE;

    use super::*;

    fn session_file(session_id: &str, started_ms: u64, name: &str) -> String {
        format!(
            r#"{{"pid":1,"sessionId":"{session_id}","startedAt":{started_ms},"messagingSocketPath":"/tmp/cc-socks/1.sock","name":"{name}"}}"#
        )
    }

    #[test]
    fn the_live_list_is_one_entry_per_session_and_skips_what_it_cannot_read() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".claude").join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let earlier = session_file("shared", 100, "code-12");
        let later = session_file("shared", 200, "code-13");
        let other = session_file("other", 150, "code-14");
        let in_a_key = session_file("from-key", 150, "code-15");
        let padding = " ".repeat(64 * 1024);
        let too_large = format!("{}{padding}", session_file("too-large", 150, "code-16"));
        fs::write(sessions.join("a.json"), earlier).unwrap();
        fs::write(sessions.join("b.json"), later).unwrap();
        fs::write(sessions.join("c.json"), other).unwrap();
        fs::write(sessions.join("d.key"), in_a_key).unwrap();
        fs::write(sessions.join("e.json"), "not json").unwrap();
        fs::write(sessions.join("f.json"), too_large).unwrap();

        let mut live = live_sessions(&CLAUDE, &|_| None, home.path());
        live.sort_by(|left, right| left.session_id.cmp(&right.session_id));
        let ids: Vec<&str> = live
            .iter()
            .map(|session| session.session_id.as_str())
            .collect();
        assert_eq!(ids, ["other", "shared"]);
        assert_eq!(live[1].name.as_deref(), Some("code-13"));

        let moved = tempfile::tempdir().unwrap();
        let moved_path = moved.path().to_string_lossy().to_string();
        let env = move |name: &str| {
            if name == "CLAUDE_CONFIG_DIR" {
                return Some(moved_path.clone());
            }
            None
        };
        assert_eq!(live_sessions(&CLAUDE, &env, home.path()), Vec::new());
    }
}
