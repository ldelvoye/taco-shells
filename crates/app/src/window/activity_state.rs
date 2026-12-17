//! The window's activity log and shared things: what it watches, folds and opens.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui::{AppContext, Context, FocusHandle};
use taco_protocol::{
    ActivityRequest, AgentMap, AgentRow, DrawnState, HarnessId, SharedTarget, SharedThing,
    TerminalId,
};
use taco_rules::selected_terminal;
use taco_services::AgentMenuAction;

use super::WindowView;
use crate::activity_log::ActivityLog;
use crate::addresses::{SHARED_SCHEMES, may_open};
use crate::look::Look;
use crate::shared_view::{Content, OpenedThing, file_content};

/// Agent Activity's log, what is unfolded in it, and the shared thing opened in the middle.
pub(super) struct ActivityState {
    pub(super) log: ActivityLog,
    pub(super) map: Rc<AgentMap>,
    /// The stretch numbers whose steps are shown.
    pub(super) folds_open: HashSet<u64>,
    /// The `seq` of each long text in the log shown whole.
    pub(super) texts_open: HashSet<u64>,
    /// Whether Shared lists every thing rather than the newest few.
    pub(super) shared_all_shown: bool,
    /// A shared thing shown in the middle in place of the terminal, under any page.
    pub(super) opened: Option<OpenedThing>,
    pub(super) opened_focus: FocusHandle,
}

pub(super) fn can_watch(terminal: &TerminalId, rows: &BTreeMap<TerminalId, AgentRow>) -> bool {
    let row = rows.get(terminal);
    row.is_none_or(|row| row.session_id.is_some())
}

impl WindowView {
    /// A status-only agent must not inherit the previous session's log.
    pub(super) fn watch_activity(&mut self, drawn: &DrawnState) {
        let mut wanted = None;
        let activity = drawn.panels.place(taco_protocol::Panel::AgentActivity);
        if activity.open {
            let selected = selected_terminal(drawn.arrangement.as_ref());
            if let Some(terminal) = selected
                && can_watch(terminal, &drawn.agent_rows)
            {
                wanted = Some(terminal.clone());
            }
        }
        if wanted == self.activity.log.terminal {
            return;
        }
        self.activity.log = ActivityLog {
            terminal: wanted.clone(),
            ..ActivityLog::default()
        };
        self.activity.folds_open.clear();
        self.activity.texts_open.clear();
        self.activity.shared_all_shown = false;
        let request = ActivityRequest::Watch { terminal: wanted };
        self.port.activity(request);
    }

    pub(crate) fn set_up(&self, harness: &HarnessId, action: AgentMenuAction) {
        self.services.agent_action(harness, action);
    }

    pub(crate) fn dismiss_notice(&self, harness: &HarnessId) {
        self.services.dismiss_notice(harness);
    }

    pub(crate) fn toggle_fold(&mut self, stretch: u64, cx: &mut Context<Self>) {
        toggle(&mut self.activity.folds_open, stretch);
        cx.notify();
    }

    pub(crate) fn toggle_text(&mut self, seq: u64, cx: &mut Context<Self>) {
        toggle(&mut self.activity.texts_open, seq);
        cx.notify();
    }

    pub(crate) fn toggle_shared_all(&mut self, cx: &mut Context<Self>) {
        self.activity.shared_all_shown = !self.activity.shared_all_shown;
        cx.notify();
    }

    /// A shared thing opened: an https link in the browser, anything else in the middle; nothing is handed to the system.
    pub(crate) fn open_shared(&mut self, thing: &SharedThing, cx: &mut Context<Self>) {
        let Some(terminal) = self.activity.log.terminal.clone() else {
            return;
        };
        let content = match &thing.target {
            SharedTarget::Link { url } | SharedTarget::PullRequest { url: Some(url), .. } => {
                if may_open(url, &SHARED_SCHEMES) {
                    cx.open_url(url);
                    return;
                }
                Content::Address(url.clone())
            }
            SharedTarget::PullRequest { url: None, .. } => return,
            SharedTarget::Text { .. } => {
                let request = ActivityRequest::Body {
                    terminal: terminal.clone(),
                    thing: thing.id,
                };
                self.port.activity(request);
                Content::Loading
            }
            SharedTarget::File { path } => {
                let look = self.look.clone();
                Self::read_shared_file(&terminal, thing.id, path.clone(), look, cx);
                Content::Loading
            }
        };
        self.picture.reset();
        self.activity.opened = Some(OpenedThing {
            terminal,
            thing: thing.clone(),
            content,
        });
        self.keyboard.opened_wants_keyboard = true;
        cx.notify();
    }

    fn read_shared_file(
        terminal: &TerminalId,
        thing: u64,
        path: String,
        look: Look,
        cx: &mut Context<Self>,
    ) {
        let terminal = terminal.clone();
        let read_with = look.appearance;
        let reading = cx.background_spawn(async move { file_content(&path, &look) });
        let filling = cx.spawn(async move |this, cx| {
            let content = reading.await;
            this.update(cx, |view, cx| {
                view.fill_opened(&terminal, thing, content, cx);
                if view.look.appearance != read_with {
                    view.retheme_opened(cx);
                }
            })
            .ok();
        });
        filling.detach();
    }

    /// What a shared thing holds, shown only while that thing is still the one open.
    pub(super) fn fill_opened(
        &mut self,
        terminal: &TerminalId,
        thing: u64,
        content: Content,
        cx: &mut Context<Self>,
    ) {
        let Some(opened) = &mut self.activity.opened else {
            return;
        };
        let still_open = &opened.terminal == terminal && opened.thing.id == thing;
        if !still_open {
            return;
        }
        opened.content = content;
        cx.notify();
    }

    pub(crate) fn close_opened(&mut self, cx: &mut Context<Self>) {
        let was_open = self.activity.opened.take().is_some();
        if was_open {
            self.picture.reset();
            self.keyboard.terminal_wants_keyboard = true;
            cx.notify();
        }
    }

    // A thing belongs to the terminal whose log it came from, so another selection closes it.
    pub(super) fn close_opened_elsewhere(&mut self, drawn: &DrawnState) {
        let Some(opened) = &self.activity.opened else {
            return;
        };
        let selected = selected_terminal(drawn.arrangement.as_ref());
        if selected != Some(&opened.terminal) || !can_watch(&opened.terminal, &drawn.agent_rows) {
            self.activity.opened = None;
            self.picture.reset();
            self.keyboard.terminal_wants_keyboard = true;
        }
    }

    pub(crate) fn show_older(&self) {
        let Some(terminal) = &self.activity.log.terminal else {
            return;
        };
        let Some(before) = self.activity.log.oldest() else {
            return;
        };
        let request = ActivityRequest::Older {
            terminal: terminal.clone(),
            before,
        };
        self.port.activity(request);
    }
}

fn toggle(shown: &mut HashSet<u64>, key: u64) {
    let was_shown = shown.remove(&key);
    if !was_shown {
        shown.insert(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taco_protocol::{AgentRow, RowState};

    #[test]
    fn a_status_only_row_does_not_watch_the_previous_sessions_log() {
        let terminal = TerminalId("t1".into());
        let mut row = AgentRow {
            harness: HarnessId("test".into()),
            session_id: Some("session".into()),
            state: RowState::Working,
            state_since_ms: 0,
            has_conversation: false,
            question: None,
        };
        let mut rows = BTreeMap::new();
        rows.insert(terminal.clone(), row.clone());
        assert!(can_watch(&terminal, &rows));
        row.session_id = None;
        rows.insert(terminal.clone(), row);
        assert!(!can_watch(&terminal, &rows));
    }
}
