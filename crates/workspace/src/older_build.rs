use taco_protocol::Notice;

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NewerFiles {
    pub save: bool,
    pub agent_map: bool,
    pub session: bool,
}

/// The card an older build shows once, naming what it could not read.
pub(crate) fn older_build_notice(found: NewerFiles, version: &str, kept_folder: &str) -> Notice {
    let (what, kept) = if found.save && found.agent_map {
        (SAVE_AND_MAP, KEPT_BOTH)
    } else if found.save {
        (SAVE_ONLY, KEPT_SAVE)
    } else if found.agent_map {
        (MAP_ONLY, KEPT_MAP)
    } else {
        (SESSION, KEPT_SESSION)
    };
    let first = format!("Version {version} is older than the one that last ran here. {what}");
    let second = format!("Nothing was deleted: {kept} kept in {kept_folder} for 30 days.");
    Notice {
        title: TITLE.to_string(),
        lines: vec![first, second],
    }
}
