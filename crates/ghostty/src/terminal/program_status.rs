use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;

use taco_protocol::{ProgramState, ProgramStatus, ProgramStatusKind};

use super::{Effects, Error, Terminal, check};
use crate::sys;

const MAX_FIELD_BYTES: usize = 256;
const MAX_REPORTS_PER_WRITE: usize = 64;

impl Terminal {
    pub fn set_program_status(&mut self, enabled: bool) -> Result<(), Error> {
        let callback = if enabled {
            on_program_status as *const c_void
        } else {
            ptr::null()
        };
        let option = sys::GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS;
        let result = unsafe { sys::ghostty_terminal_set(self.raw, option, callback) };
        check(result, "set the program status callback")
    }

    pub fn take_program_statuses(&mut self) -> VecDeque<ProgramStatus> {
        let effects = self.effects();
        std::mem::take(&mut effects.program_statuses)
    }
}

unsafe extern "C" fn on_program_status(
    _terminal: sys::GhosttyTerminal,
    userdata: *mut c_void,
    report: *const sys::GhosttyTerminalProgramStatus,
) {
    let report = unsafe { &*report };
    let state = match report.state {
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_IDLE => ProgramState::Idle,
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_WORKING => {
            ProgramState::Working
        }
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_DONE => ProgramState::Done,
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_BLOCKED => {
            ProgramState::Blocked
        }
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_ERROR => ProgramState::Error,
        sys::GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_CLEAR => ProgramState::Clear,
        _ => return,
    };
    let kind = match report.kind {
        sys::GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_PERMISSION => {
            Some(ProgramStatusKind::Permission)
        }
        sys::GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_QUESTION => {
            Some(ProgramStatusKind::Question)
        }
        sys::GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_AUTH => {
            Some(ProgramStatusKind::Auth)
        }
        _ => None,
    };
    let Some(app) = (unsafe { copy_field(report.app) }) else {
        return;
    };
    let Some(record_id) = (unsafe { copy_field(report.id) }) else {
        return;
    };
    let status = ProgramStatus {
        app,
        record_id,
        state,
        kind,
    };
    let effects = unsafe { &mut *(userdata as *mut Effects) };
    let reports = &mut effects.program_statuses;
    if reports.back() == Some(&status) {
        return;
    }
    if reports.len() == MAX_REPORTS_PER_WRITE {
        reports.pop_front();
    }
    reports.push_back(status);
}

unsafe fn copy_field(value: sys::GhosttyString) -> Option<String> {
    if value.len == 0 {
        return Some(String::new());
    }
    if value.len > MAX_FIELD_BYTES {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    let text = std::str::from_utf8(bytes).ok()?;
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_oversized_record_id_is_rejected_instead_of_aliasing_its_prefix() {
        let bytes = [b'x'; MAX_FIELD_BYTES + 1];
        let id = sys::GhosttyString {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };
        let copied = unsafe { copy_field(id) };
        assert_eq!(copied, None);
    }
}
