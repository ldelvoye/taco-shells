use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::activity::Step;
use crate::ids::TerminalId;

pub use self::strength::{GONE_AT, TALK_CAP, is_gone};

mod strength;

pub const RECENT_STEPS: usize = 8;

/// Every terminal's agents and the messages between them, as one graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentMap {
    pub agents: Vec<MapAgent>,
    pub talks: Vec<MapTalk>,
    /// Each terminal's tick count: one per prompt, newly opened batch of subagents, or message to or from another agent.
    #[serde(default)]
    pub ticks: BTreeMap<TerminalId, u64>,
}

/// One terminal's agent and its subagents, in start order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapAgent {
    pub terminal: TerminalId,
    pub subagents: Vec<MapSubagent>,
}

/// A subagent an agent called, with what it was asked, what it did and what it reported.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapSubagent {
    pub id: String,
    /// Another subagent's id; none for the terminal's own agent.
    pub parent: Option<String>,
    pub description: Option<String>,
    pub brief: Option<String>,
    pub kind: Option<String>,
    /// The number of the group of subagents called together.
    pub batch: u32,
    pub running: bool,
    pub steps: u32,
    /// The last steps taken, newest last, at most `RECENT_STEPS`.
    pub recent_steps: Vec<Step>,
    pub report: Option<String>,
    pub started_ms: u64,
    pub stopped_ms: Option<u64>,
    /// The terminal's tick count when it stopped; none while it runs.
    #[serde(default)]
    pub finished_tick: Option<u64>,
}

/// The other end of a talk: a terminal in this window, or an agent outside it by its label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MapPeer {
    /// Another terminal in this window.
    Terminal(TerminalId),
    /// An agent outside this window, by the name or address it was reached by.
    Outside(String),
}

/// The messages between a terminal and one peer; between two terminals, `terminal` is the smaller id and `peer` the larger.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapTalk {
    pub terminal: TerminalId,
    pub peer: MapPeer,
    pub messages: Vec<MapMessage>,
}

/// One message of a talk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapMessage {
    pub at_ms: u64,
    /// True when `terminal` sent it, false when the peer did.
    pub from_terminal: bool,
    pub text: String,
    /// The sender's few words on what the message is about.
    pub summary: Option<String>,
    /// The terminal's tick count right after its half of this message; none until that half arrives.
    #[serde(default)]
    pub terminal_tick: Option<u64>,
    /// The peer's tick count right after its half of this message; none until that half arrives or for an outside peer.
    #[serde(default)]
    pub peer_tick: Option<u64>,
}
