use taco_agents::{HARNESSES, StatusAction};
use taco_protocol::{AgentRow, ProgramStatus, RowState, TerminalId};

use super::{AgentRows, Owner, TrackedRow, set_state, state_after};

pub(crate) enum StatusChange {
    Started,
    Updated,
    Unchanged,
}

pub(crate) fn apply_status(
    rows: &mut AgentRows,
    terminal: &TerminalId,
    report: &ProgramStatus,
    on_screen: bool,
    now_ms: u64,
) -> StatusChange {
    let Some(row) = rows.get_mut(terminal) else {
        return start(rows, terminal, report, on_screen, now_ms);
    };
    let reader = match &mut row.owner {
        Owner::Hooks => return StatusChange::Unchanged,
        Owner::Released => return start(rows, terminal, report, on_screen, now_ms),
        Owner::Reports(reader) => reader,
    };
    let Some(action) = reader.read(report) else {
        return StatusChange::Unchanged;
    };
    if action == StatusAction::Clear {
        rows.remove(terminal);
        return StatusChange::Updated;
    }
    let previous = row.shown.state;
    apply(&mut row.shown, action, on_screen, now_ms);
    if previous == row.shown.state {
        return StatusChange::Unchanged;
    }
    StatusChange::Updated
}

fn start(
    rows: &mut AgentRows,
    terminal: &TerminalId,
    report: &ProgramStatus,
    on_screen: bool,
    now_ms: u64,
) -> StatusChange {
    for harness in HARNESSES {
        let Some(mut reader) = harness.status_reader(&report.app) else {
            continue;
        };
        let Some(action) = reader.read(report) else {
            continue;
        };
        if action == StatusAction::Clear {
            return StatusChange::Unchanged;
        }
        let mut shown = AgentRow {
            harness: harness.id(),
            session_id: None,
            state: RowState::Idle,
            state_since_ms: now_ms,
            has_conversation: false,
            question: None,
        };
        apply(&mut shown, action, on_screen, now_ms);
        let row = TrackedRow {
            shown,
            owner: Owner::Reports(reader),
        };
        rows.insert(terminal.clone(), row);
        return StatusChange::Started;
    }
    StatusChange::Unchanged
}

fn apply(row: &mut AgentRow, action: StatusAction, on_screen: bool, now_ms: u64) {
    let state = match action {
        StatusAction::Signal(signal) => state_after(signal, on_screen),
        // A completion stays unread until the terminal is shown or work restarts.
        StatusAction::Idle if row.state == RowState::Done => return,
        StatusAction::Idle => RowState::Idle,
        StatusAction::Clear => return,
    };
    set_state(row, state, now_ms);
}
