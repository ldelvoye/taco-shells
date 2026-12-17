use std::collections::VecDeque;

use taco_protocol::{AgentSignal, ProgramState, ProgramStatus};

use crate::{AgentTitle, Harness, StatusAction, StatusReader};

const APP: &str = "codex";
const MAX_CHILDREN: usize = 64;
const SPINNER: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";
const ACTION_PREFIXES: [&str; 2] = ["[ ! ] Action Required", "[ . ] Action Required"];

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
    root: Option<StatusAction>,
    children: VecDeque<ProgramStatus>,
    action_required: bool,
}

fn status_reader(app: &str) -> Option<Box<dyn StatusReader>> {
    if app != APP {
        return None;
    }
    let reader = Reader {
        root: None,
        children: VecDeque::new(),
        action_required: false,
    };
    let reader = Box::new(reader);
    Some(reader)
}

impl Reader {
    fn working(&self) -> bool {
        self.root == Some(StatusAction::Signal(AgentSignal::Working))
    }

    fn belongs_to_codex(&self, child: &ProgramStatus) -> bool {
        if !child.app.is_empty() {
            return child.app == APP;
        }
        let mut path = child.record_id.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            let mut records = self.children.iter();
            let named = records.find(|item| item.record_id == parent && !item.app.is_empty());
            if let Some(record) = named {
                return record.app == APP;
            }
            path = parent;
        }
        self.root.is_some()
    }

    fn blocked(&self) -> bool {
        self.children
            .iter()
            .any(|child| child.state == ProgramState::Blocked && self.belongs_to_codex(child))
    }

    fn update_child(&mut self, report: &ProgramStatus) {
        let id = &report.record_id;
        if report.state == ProgramState::Clear {
            let prefix = format!("{id}/");
            self.children
                .retain(|child| child.record_id != *id && !child.record_id.starts_with(&prefix));
            return;
        }
        self.children.retain(|child| child.record_id != *id);
        if self.children.len() == MAX_CHILDREN {
            self.children.pop_front();
        }
        self.children.push_back(report.clone());
    }
}

impl StatusReader for Reader {
    // Codex asks async questions in the title while its status still says Working.
    fn title_changed(&mut self, title: &str) -> Option<AgentSignal> {
        let required = action_title(title).is_some();
        if self.action_required == required {
            return None;
        }
        self.action_required = required;
        if !self.working() || self.blocked() {
            return None;
        }
        if required {
            return Some(AgentSignal::Needs);
        }
        Some(AgentSignal::Working)
    }

    fn read(&mut self, report: &ProgramStatus) -> Option<StatusAction> {
        let is_child = !report.record_id.is_empty();
        let was_blocked = is_child && self.blocked();
        if report.record_id.is_empty() {
            let anonymous_clear = report.app.is_empty() && report.state == ProgramState::Clear;
            if report.app != APP && !anonymous_clear {
                return None;
            }
            let action = match report.state {
                ProgramState::Working => StatusAction::Signal(AgentSignal::Working),
                ProgramState::Blocked => StatusAction::Signal(AgentSignal::Needs),
                ProgramState::Done | ProgramState::Error => {
                    StatusAction::Signal(AgentSignal::Stopped)
                }
                ProgramState::Idle => StatusAction::Idle,
                ProgramState::Clear => {
                    self.children.clear();
                    self.root = None;
                    self.action_required = false;
                    return Some(StatusAction::Clear);
                }
            };
            self.root = Some(action);
        } else {
            self.update_child(report);
        }
        if self.blocked() || (self.action_required && self.working()) {
            return Some(StatusAction::Signal(AgentSignal::Needs));
        }
        if is_child && !was_blocked {
            return None;
        }
        match self.root {
            Some(action) => Some(action),
            None => Some(StatusAction::Idle),
        }
    }
}

fn action_title(title: &str) -> Option<&str> {
    for prefix in ACTION_PREFIXES {
        if title == prefix {
            return Some(CODEX.name());
        }
        if let Some(rest) = title.strip_prefix(prefix) {
            return rest.strip_prefix(" | ");
        }
    }
    None
}

fn title_of(title: &str) -> AgentTitle {
    let mut chars = title.chars();
    let first = chars.next();
    let mut name = title;
    if let Some(rest) = action_title(title) {
        name = rest;
    } else if first.is_some_and(|glyph| SPINNER.contains(glyph))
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
            (ProgramState::Blocked, "menu", Some(Signal(Needs))),
            (ProgramState::Working, "menu", Some(Signal(Working))),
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
    fn an_unnamed_child_uses_the_nearest_named_ancestor() {
        use AgentSignal::{Needs, Working};
        use StatusAction::Signal;

        let codex = harness_of("codex").unwrap();
        let mut reader = codex.status_reader("codex").unwrap();
        let root = report(ProgramState::Working, "");
        reader.read(&root);
        let mut child = report(ProgramState::Blocked, "setup/prompt");
        child.app.clear();
        assert_eq!(reader.read(&child), Some(Signal(Needs)));
        child.state = ProgramState::Done;
        assert_eq!(reader.read(&child), Some(Signal(Working)));
        let mut parent = report(ProgramState::Working, "setup");
        parent.app = "other".into();
        reader.read(&parent);
        child.state = ProgramState::Blocked;
        assert_eq!(reader.read(&child), None);
    }

    #[test]
    fn a_burst_of_child_updates_retires_the_oldest_waiter() {
        let codex = harness_of("codex").unwrap();
        let mut reader = codex.status_reader("codex").unwrap();
        let blocker = report(ProgramState::Blocked, "startup");
        reader.read(&blocker);
        for index in 0..64 {
            let id = format!("job/{index}");
            let child = report(ProgramState::Done, &id);
            reader.read(&child);
        }
        let idle = report(ProgramState::Idle, "");
        assert_eq!(reader.read(&idle), Some(StatusAction::Idle));
    }

    #[test]
    fn title_cleanup_keeps_the_thread_and_project_and_never_signals_idle() {
        let codex = harness_of("codex").unwrap();
        for (title, name) in [
            ("⠋ project", "project"),
            ("⠏ task | project", "task | project"),
            ("[ ! ] Action Required | task | project", "task | project"),
            ("[ . ] Action Required | task | project", "task | project"),
            ("[ ! ] Action Required", "Codex"),
            (
                "[ ! ] Action Required reading",
                "[ ! ] Action Required reading",
            ),
            ("Action Required | project", "Action Required | project"),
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
