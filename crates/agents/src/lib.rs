//! What the app knows about each coding agent.

mod claude;
mod codex;
mod harness;

pub use claude::CLAUDE;
pub use claude::{
    ACTIVITY_SERVER, ACTIVITY_TOOLS, DRAW_TOOL, FIND_TOOL, MAP_TOOL, NOTE_TOOL, NOW_TOOL,
    SHARE_KINDS, SHARE_TOOL, activity_tool_of, activity_tool_prefix, is_draw_tool, is_find_tool,
    is_map_tool, reduced_payload,
};
pub use harness::{
    AgentTitle, EntryRead, Found, Harness, HarnessSetup, HookFields, LiveSession, LiveSessions,
    PullRequestSeen, StatusAction, StatusReader, StepContext, Version,
};

/// What ends a text the app cut to fit, in the log and in what it hands an agent.
pub const CUT_MARK: &str = "… (cut)";

pub static HARNESSES: &[&Harness] = &[&CLAUDE, &codex::CODEX];

/// The agent the menu names when a row has none: "Fork with Claude".
pub fn default_harness() -> &'static Harness {
    &CLAUDE
}

pub fn harness_of(id: &str) -> Option<&'static Harness> {
    let mut known = HARNESSES.iter();
    let found = known.find(|harness| harness.id == id)?;
    Some(*found)
}
