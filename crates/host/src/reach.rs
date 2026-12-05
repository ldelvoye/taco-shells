//! Who to message for each running session in a find answer.

use std::collections::BTreeMap;

use taco_agents::{LiveSession, harness_of};
use taco_protocol::{FindAnswer, FoundSession, HarnessId, Reach, SessionState};
use taco_services::live_sessions;

// Gives each running session who to message; `read` holds each agent's live list, read once for the whole answer.
fn reach_sessions(
    sessions: &mut [FoundSession],
    live: &dyn Fn(&HarnessId) -> Vec<LiveSession>,
    read: &mut BTreeMap<HarnessId, Vec<LiveSession>>,
) {
    for session in sessions {
        if session.state != SessionState::Running {
            continue;
        }
        let harness = session.harness.clone();
        let listed = read
            .entry(harness)
            .or_insert_with(|| live(&session.harness));
        let mut entries = listed.iter();
        let found = entries.find(|entry| entry.session_id == session.session_id);
        let Some(entry) = found else {
            continue;
        };
        let reach = Reach {
            name: entry.name.clone(),
            address: entry.address.clone(),
        };
        session.reach = Some(reach);
    }
}

pub(crate) fn with_reach(
    answer: FindAnswer,
    live: &dyn Fn(&HarnessId) -> Vec<LiveSession>,
) -> FindAnswer {
    let mut read = BTreeMap::new();
    match answer {
        FindAnswer::Search(mut found) => {
            reach_sessions(&mut found.sessions, live, &mut read);
            FindAnswer::Search(found)
        }
        FindAnswer::Topics(mut found) => {
            for topic in &mut found.topics {
                reach_sessions(&mut topic.sessions, live, &mut read);
            }
            FindAnswer::Topics(found)
        }
        FindAnswer::Refused(reason) => FindAnswer::Refused(reason),
    }
}

// The agent's own list of running sessions, read from its config folder at this moment.
pub(crate) fn live_now(harness: &HarnessId) -> Vec<LiveSession> {
    let Some(known) = harness_of(&harness.0) else {
        return Vec::new();
    };
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let env = |name: &str| std::env::var(name).ok();
    live_sessions(known, &env, &home)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use taco_agents::LiveSession;
    use taco_protocol::{
        FindAnswer, FoundSession, FoundSessions, FoundTopic, FoundTopics, HarnessId, Reach,
        SessionState,
    };

    use super::with_reach;

    fn found_session(session_id: &str, state: SessionState) -> FoundSession {
        FoundSession {
            harness: HarnessId("claude".to_string()),
            session_id: session_id.to_string(),
            state,
            now: None,
            cwd: None,
            place: None,
            reach: None,
            lines: Vec::new(),
            more_lines: 0,
        }
    }

    fn live_session(session_id: &str, name: &str, address: &str) -> LiveSession {
        LiveSession {
            session_id: session_id.to_string(),
            name: Some(name.to_string()),
            address: Some(address.to_string()),
            started_ms: None,
        }
    }

    fn sessions_of(answer: &FindAnswer) -> Vec<FoundSession> {
        match answer {
            FindAnswer::Search(found) => found.sessions.clone(),
            FindAnswer::Topics(found) => {
                let mut sessions = Vec::new();
                for topic in &found.topics {
                    let held = topic.sessions.clone();
                    sessions.extend(held);
                }
                sessions
            }
            FindAnswer::Refused(_) => Vec::new(),
        }
    }

    #[test]
    fn only_running_sessions_are_given_who_to_message_and_the_live_list_is_read_once_per_agent() {
        let address = "uds:/tmp/cc-socks/9.sock";
        let reach = Reach {
            name: Some("code-13".to_string()),
            address: Some(address.to_string()),
        };
        let reads = Cell::new(0);
        let live = |harness: &HarnessId| {
            assert_eq!(harness.0, "claude");
            reads.set(reads.get() + 1);
            vec![
                live_session("S1", "code-13", address),
                live_session("S2", "code-14", "uds:/tmp/cc-socks/10.sock"),
                live_session("S3", "code-15", "uds:/tmp/cc-socks/11.sock"),
            ]
        };

        let searched = FindAnswer::Search(FoundSessions {
            sessions: vec![
                found_session("S1", SessionState::Running),
                found_session("S2", SessionState::Stopped),
                found_session("S3", SessionState::Cleared),
                found_session("S4", SessionState::Running),
            ],
            more: 0,
        });
        let reached = with_reach(searched, &live);
        let sessions = sessions_of(&reached);
        let reaches: Vec<Option<Reach>> =
            sessions.into_iter().map(|session| session.reach).collect();
        assert_eq!(reaches, vec![Some(reach.clone()), None, None, None]);
        assert_eq!(reads.get(), 1);

        let first = FoundTopic {
            topic: "CTRL-113".to_string(),
            sessions: vec![found_session("S1", SessionState::Running)],
        };
        let second = FoundTopic {
            topic: "CTRL-114".to_string(),
            sessions: vec![
                found_session("S1", SessionState::Running),
                found_session("S2", SessionState::Stopped),
            ],
        };
        let topics = FindAnswer::Topics(FoundTopics {
            topics: vec![first, second],
            more: 0,
        });
        let reached = with_reach(topics, &live);
        let sessions = sessions_of(&reached);
        let reaches: Vec<Option<Reach>> =
            sessions.into_iter().map(|session| session.reach).collect();
        assert_eq!(reaches, vec![Some(reach.clone()), Some(reach), None]);
        assert_eq!(reads.get(), 2);
    }
}
