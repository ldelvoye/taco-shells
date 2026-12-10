use taco_protocol::OlderBuildCard;

use crate::activity::KEPT_LOG_MS;

const MS_PER_DAY: u64 = 24 * 60 * 60 * 1000;
const TITLE: &str = "You're running an older Taco Shells";
const SAVE_ONLY: &str = "It can't read your saved terminals, so it opened a fresh one.";
const MAP_ONLY: &str = "It can't read your agent map, so the map starts empty.";
const SAVE_AND_MAP: &str = "It can't read your saved terminals or agent map, so both start fresh.";
const SESSION: &str =
    "It can't read this session's current task and Shared list, so they start empty.";
const KEPT_SAVE: &str = "the newer save is";
const KEPT_MAP: &str = "the newer map is";
const KEPT_BOTH: &str = "the newer files are";
const KEPT_SESSION: &str = "the newer file is";

/// The stored files a run found that a newer build wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewerFiles {
    Save,
    AgentMap,
    SaveAndAgentMap,
    Session,
}

/// The card an older build shows once, naming what it could not read.
pub(crate) fn older_build_card(
    found: NewerFiles,
    version: &str,
    kept_folder: &str,
) -> OlderBuildCard {
    let (what, kept) = match found {
        NewerFiles::Save => (SAVE_ONLY, KEPT_SAVE),
        NewerFiles::AgentMap => (MAP_ONLY, KEPT_MAP),
        NewerFiles::SaveAndAgentMap => (SAVE_AND_MAP, KEPT_BOTH),
        NewerFiles::Session => (SESSION, KEPT_SESSION),
    };
    let days = KEPT_LOG_MS / MS_PER_DAY;
    let first = format!("Version {version} is older than the one that last ran here. {what}");
    let second = format!("Nothing was deleted: {kept} kept in {kept_folder} for {days} days.");
    OlderBuildCard {
        title: TITLE.to_string(),
        lines: vec![first, second],
    }
}
