use serde::{Deserialize, Serialize};

use crate::colors::TerminalColors;
use crate::ids::TerminalId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramStatusKind {
    Permission,
    Question,
    Auth,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramStatus {
    pub app: String,
    /// Empty for the whole program. Clearing an ID also clears its slash-separated descendants.
    pub record_id: String,
    pub state: ProgramState,
    pub kind: Option<ProgramStatusKind>,
}

impl ProgramStatus {
    pub fn clear_all() -> Self {
        Self {
            app: String::new(),
            record_id: String::new(),
            state: ProgramState::Clear,
            kind: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
}

/// The size of one cell in the window's font, which a program's size reports (CSI 14, 16 and 18 t) answer from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellSize {
    pub width_px: u32,
    pub height_px: u32,
}

/// A terminal to open: the workspace has already named it and placed it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalStart {
    pub id: TerminalId,
    /// The directory to start in; the home directory when none.
    pub directory: Option<String>,
    /// Typed into the shell once it has started.
    pub command: Option<String>,
    pub size: TerminalSize,
}

/// What the app sends the runtime on the control connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeCommand {
    /// Returns at once. A shell that cannot start reports an exit like any other.
    Open(TerminalStart),
    Close {
        id: TerminalId,
    },
    Scrollback {
        lines: u32,
    },
    Colors(TerminalColors),
    ProgramStatusEnabled(bool),
    /// The cursor a terminal shows when its program has not chosen one, or has given its choice back.
    CursorDefaults {
        shape: CursorShape,
        blink: bool,
    },
    /// Whether shells started from now on get the entry named at launch for this `:`-joined variable: appended while on; while off, exactly that entry is taken out. Off until sent; running shells keep what they had.
    ListEntry {
        variable: String,
        on: bool,
    },
    /// A question, answered by a `RuntimeReport::Answer` carrying the same `ask`.
    Ask {
        ask: u64,
        query: RuntimeQuery,
    },
    /// End every shell and exit.
    Stop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeQuery {
    DirectoryOf {
        id: TerminalId,
    },
    ForegroundCommands {
        id: TerminalId,
    },
    /// The terminal whose shell is one of these process ids.
    TerminalForPids {
        pids: Vec<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeAnswer {
    Directory(Option<String>),
    Commands(Vec<String>),
    Terminal(Option<TerminalId>),
}

/// What the runtime sends the app on the control connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeReport {
    ProgramStatus {
        id: TerminalId,
        status: ProgramStatus,
    },
    /// The starting directory is the terminal's first directory report.
    Started {
        id: TerminalId,
        directory: String,
    },
    DirectoryChanged {
        id: TerminalId,
        directory: String,
    },
    Exited {
        id: TerminalId,
        code: i32,
    },
    Titled {
        id: TerminalId,
        title: String,
    },
    /// A line was submitted in the terminal.
    Submitted {
        id: TerminalId,
    },
    /// The shell left its prompt for a program (`at_prompt: false`) or has it back. Sampled after output; a terminal starts at its prompt.
    PromptChanged {
        id: TerminalId,
        at_prompt: bool,
    },
    Answer {
        ask: u64,
        value: RuntimeAnswer,
    },
}
