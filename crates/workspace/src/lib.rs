//! The terminals' arrangement, their agents, their save, and Agent Activity.

mod activity;
mod agent_map;
mod asking;
mod board;
mod history;
mod log;
mod lookup;
mod older_build;
mod outbound;
mod rows;
mod save;
mod sessions;
mod start;
mod storage;
mod stored;
mod workspace;

#[cfg(test)]
mod tests;

pub use history::SessionKey;
pub use outbound::Outbound;
pub use storage::{FileStorage, KEPT_DIRECTORY, Storage};
pub use workspace::{Options, Workspace};
