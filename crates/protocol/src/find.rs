use serde::{Deserialize, Serialize};

use crate::ids::HarnessId;

/// What an agent asks of the lookup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum FindAsk {
    /// The sessions whose own writing contains this text.
    Search { text: String },
    /// The ticket ids and pull requests the sessions mention, only those containing `text` when it is given.
    Topics {
        #[serde(default)]
        text: Option<String>,
    },
}

/// The body of a post to `routes::FIND`, with the process ids from the plugin's parent up to the terminal's shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindAskBody {
    pub pids: Vec<u32>,
    pub ask: FindAsk,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindAnswer {
    Search(FoundSessions),
    Topics(FoundTopics),
    Refused(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FoundSessions {
    pub sessions: Vec<FoundSession>,
    /// How many matching sessions were left out.
    #[serde(default)]
    pub more: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FoundTopics {
    pub topics: Vec<FoundTopic>,
    #[serde(default)]
    pub more: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundTopic {
    pub topic: String,
    /// Each session with the newest line that mentions the topic.
    pub sessions: Vec<FoundSession>,
}

/// Whether a session's agent is there to message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    /// Not running and not cleared: it can be resumed.
    Stopped,
    /// Ended by a clear: done.
    Cleared,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundSession {
    pub harness: HarnessId,
    pub session_id: String,
    pub state: SessionState,
    /// The agent's line on what it is doing, while it runs.
    #[serde(default)]
    pub now: Option<String>,
    /// The folder it ran in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Where it is, while it is the newest session of an open terminal.
    #[serde(default)]
    pub place: Option<FoundPlace>,
    /// Who to message, while it runs and its agent's live list names it.
    #[serde(default)]
    pub reach: Option<Reach>,
    /// The matching lines, newest first.
    pub lines: Vec<FoundLine>,
    /// How many matching lines were left out.
    #[serde(default)]
    pub more_lines: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundPlace {
    pub row: String,
    #[serde(default)]
    pub tab_group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reach {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundLine {
    /// When it was written; none for the current-task line and the row name.
    #[serde(default)]
    pub at_ms: Option<u64>,
    pub from: LineFrom,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineFrom {
    Prompt,
    Note,
    Now,
    Shared,
    RowName,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_reads_from_what_the_tool_sends_and_an_answer_with_fields_left_out_still_reads() {
        let search: FindAsk =
            serde_json::from_str(r#"{"action":"search","text":"CTRL-113"}"#).unwrap();
        assert_eq!(
            search,
            FindAsk::Search {
                text: "CTRL-113".into()
            }
        );
        let every_topic: FindAsk = serde_json::from_str(r#"{"action":"topics"}"#).unwrap();
        assert_eq!(every_topic, FindAsk::Topics { text: None });
        let some_topics: FindAsk =
            serde_json::from_str(r#"{"action":"topics","text":"CTRL-"}"#).unwrap();
        assert_eq!(
            some_topics,
            FindAsk::Topics {
                text: Some("CTRL-".into())
            }
        );

        let written = r#"{"harness":"claude","session_id":"s1","state":"stopped","lines":[]}"#;
        let session: FoundSession = serde_json::from_str(written).unwrap();
        assert_eq!(
            session,
            FoundSession {
                harness: HarnessId("claude".into()),
                session_id: "s1".into(),
                state: SessionState::Stopped,
                now: None,
                cwd: None,
                place: None,
                reach: None,
                lines: Vec::new(),
                more_lines: 0,
            }
        );
    }
}
