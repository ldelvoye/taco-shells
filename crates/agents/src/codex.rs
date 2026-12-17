use std::collections::HashSet;

use taco_protocol::{AgentSignal, ProgramState, ProgramStatus};

use crate::{AgentTitle, Harness, StatusAction, StatusReader};

const APP: &str = "codex";
const MAX_BLOCKERS: usize = 64;
const SPINNER: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";

pub static CODEX: Harness = Harness {
    id: APP,
    name: "Codex",
    session_id_check: |_| false,
    signal_reader: |_, _| None,
    status_reader: Some(status_reader),
    title_reader: Some(title_of),
    resume_line: |_| None,
    fork_line: None,
    question_reader: None,
    entry_reader: None,
    version_reader: None,
    hook_reader: None,
    start_source_reader: None,
    setup: None,
    live_sessions: None,
};

struct Reader {
    root: StatusAction,
    blockers: HashSet<String>,
}

fn status_reader(app: &str) -> Option<Box<dyn StatusReader>> {
    if app != APP {
        return None;
    }
    let reader = Reader {
        root: StatusAction::Idle,
        blockers: HashSet::new(),
    };
    let reader = Box::new(reader);
    Some(reader)
}

impl StatusReader for Reader {
    fn read(&mut self, report: &ProgramStatus) -> Option<StatusAction> {
        let clear = report.state == ProgramState::Clear;
        let anonymous_clear = clear && report.app.is_empty();
        if report.app != APP && !anonymous_clear {
            return None;
        }
        let id = &report.record_id;
        if clear && id.is_empty() {
            self.blockers.clear();
            self.root = StatusAction::Idle;
            return Some(StatusAction::Clear);
        }
        if clear {
            let before = self.blockers.len();
            let prefix = format!("{id}/");
            self.blockers
                .retain(|key| key != id && !key.starts_with(&prefix));
            if self.blockers.len() == before {
                return None;
            }
        } else if id.is_empty() {
            self.root = match report.state {
                ProgramState::Working => StatusAction::Signal(AgentSignal::Working),
                ProgramState::Blocked => StatusAction::Signal(AgentSignal::Needs),
                ProgramState::Done | ProgramState::Error => {
                    StatusAction::Signal(AgentSignal::Stopped)
                }
                ProgramState::Idle => StatusAction::Idle,
                ProgramState::Clear => unreachable!(),
            };
        } else if report.state == ProgramState::Blocked {
            if self.blockers.len() >= MAX_BLOCKERS {
                return None;
            }
            self.blockers.insert(id.clone());
        } else if !self.blockers.remove(id) {
            return None;
        }
        if self.blockers.is_empty() {
            return Some(self.root);
        }
        Some(StatusAction::Signal(AgentSignal::Needs))
    }
}

fn title_of(title: &str) -> AgentTitle {
    let mut chars = title.chars();
    let first = chars.next();
    let mut name = title;
    if first.is_some_and(|glyph| SPINNER.contains(glyph))
        && let Some(rest) = chars.as_str().strip_prefix(' ')
    {
        name = rest;
    }
    AgentTitle {
        name: name.to_string(),
        idle: false,
    }
}

#[cfg(test)]
mod tests {
    use taco_protocol::{AgentSignal, ProgramState, ProgramStatus};

    use crate::{CLAUDE, StatusAction, harness_of};

    fn report(state: ProgramState, id: &str) -> ProgramStatus {
        let mut app = String::from("codex");
        if state == ProgramState::Clear {
            app.clear();
        }
        ProgramStatus {
            state,
            app,
            record_id: id.to_string(),
            kind: None,
        }
    }

    #[test]
    fn only_codex_claims_its_reports_and_no_hook_can_start_a_codex_session() {
        let codex = harness_of("codex").unwrap();
        assert!(CLAUDE.status_reader("codex").is_none());
        assert!(CLAUDE.status_reader("claude-code").is_none());
        assert!(codex.status_reader("claude-code").is_none());
        assert!(codex.status_reader("").is_none());
        assert!(!codex.is_session_id("123e4567-e89b-12d3-a456-426614174000"));
        let mut reader = codex.status_reader("codex").unwrap();
        let mut other = report(ProgramState::Working, "");
        other.app = "another".into();
        assert_eq!(reader.read(&other), None);
    }

    #[test]
    fn blockers_hold_the_latest_root_until_the_last_clear() {
        use AgentSignal::{Needs, Stopped, Working};
        use StatusAction::{Clear, Idle, Signal};

        let codex = harness_of("codex").unwrap();
        let mut reader = codex.status_reader("codex").unwrap();
        let cases = [
            (ProgramState::Idle, "", Some(Idle)),
            (ProgramState::Working, "", Some(Signal(Working))),
            (ProgramState::Blocked, "startup/trust", Some(Signal(Needs))),
            (ProgramState::Blocked, "startup/hooks", Some(Signal(Needs))),
            (ProgramState::Done, "", Some(Signal(Needs))),
            (ProgramState::Clear, "startup/hooks", Some(Signal(Needs))),
            (ProgramState::Clear, "startup/trust", Some(Signal(Stopped))),
            (ProgramState::Blocked, "startup/trust", Some(Signal(Needs))),
            (ProgramState::Blocked, "startup/hooks", Some(Signal(Needs))),
            (ProgramState::Blocked, "startup2", Some(Signal(Needs))),
            (ProgramState::Clear, "startup", Some(Signal(Needs))),
            (ProgramState::Clear, "startup2", Some(Signal(Stopped))),
            (ProgramState::Idle, "", Some(Idle)),
            (ProgramState::Blocked, "", Some(Signal(Needs))),
            (ProgramState::Working, "", Some(Signal(Working))),
            (ProgramState::Error, "", Some(Signal(Stopped))),
            (ProgramState::Blocked, "startup/trust", Some(Signal(Needs))),
            (ProgramState::Clear, "", Some(Clear)),
            (ProgramState::Idle, "", Some(Idle)),
        ];
        for (state, id, expected) in cases {
            let event = report(state, id);
            assert_eq!(reader.read(&event), expected, "{event:?}");
        }
    }

    #[test]
    fn only_a_known_spinner_and_space_are_removed_and_never_signal_idle() {
        let codex = harness_of("codex").unwrap();
        for (title, name) in [
            ("⠋ project", "project"),
            ("⠏ task | project", "task | project"),
            ("⠋project", "⠋project"),
            ("✳ project", "✳ project"),
            ("project", "project"),
        ] {
            let read = codex.title_of(title);
            assert_eq!(read.name, name);
            assert!(!read.idle);
        }
    }
}
