//! The workspace's answers to what the window asks for: opening, forking and closing terminals, tab groups and panels.

use taco_protocol::{ConfigFile, RuntimeCommand, TabGroupId, TerminalId, WorkspaceRequest};
use taco_rules::{
    add_row_to, apply_drop, can_fork, close_panel, create_tab_group, fork_name_for, fork_row,
    locate_row, move_panel, open_panel, rename_tab_group, resize_panel, select_row,
    toggle_tab_group, ungroup_tab_group,
};

use super::Workspace;
use crate::outbound::Outbound;
use crate::start::{ShellStart, editor_command, fork_start};

// A request's answer: whether it was taken, and the tab group it made, if any.
fn accepted(tab_group: Option<TabGroupId>) -> (bool, Option<TabGroupId>) {
    (true, tab_group)
}

fn refused() -> (bool, Option<TabGroupId>) {
    (false, None)
}

impl Workspace {
    pub(super) fn answer(
        &mut self,
        request: WorkspaceRequest,
        out: &mut Vec<Outbound>,
    ) -> (bool, Option<TabGroupId>) {
        let opens = matches!(
            request,
            WorkspaceRequest::OpenTerminal { .. }
                | WorkspaceRequest::OpenTerminalIn { .. }
                | WorkspaceRequest::ForkTerminal { .. }
        );
        if self.runtime_gone && opens {
            return refused();
        }

        match request {
            WorkspaceRequest::OpenTerminal { file } => {
                self.open_terminal(file, out);
                accepted(None)
            }
            WorkspaceRequest::OpenTerminalIn { tab_group } => {
                self.open_terminal_in(tab_group, out);
                accepted(None)
            }
            WorkspaceRequest::ForkTerminal { terminal } => self.fork(&terminal, out),
            WorkspaceRequest::CloseTerminal { terminal } => {
                if self.holds(&terminal) {
                    out.push(Outbound::Runtime(RuntimeCommand::Close { id: terminal }));
                }
                accepted(None)
            }
            WorkspaceRequest::FocusReported { terminal, count } => {
                // always recorded: the window holds its own selection until this count catches up
                if count > self.focus_count {
                    self.focus_count = count;
                }
                self.change_arrangement(|arrangement| select_row(arrangement, &terminal));
                accepted(None)
            }
            WorkspaceRequest::Dropped { dragged, place } => {
                if self.change_arrangement(|arrangement| apply_drop(arrangement, &dragged, &place))
                {
                    self.refocus += 1;
                }
                accepted(None)
            }
            WorkspaceRequest::TabGroupCreated { terminal } => self.tab_group_created(&terminal),
            WorkspaceRequest::TabGroupRenamed { id, name } => {
                self.change_arrangement(|arrangement| rename_tab_group(arrangement, &id, &name));
                accepted(None)
            }
            WorkspaceRequest::TabGroupUngrouped { id } => {
                self.change_arrangement(|arrangement| ungroup_tab_group(arrangement, &id));
                accepted(None)
            }
            WorkspaceRequest::TabGroupToggled { id } => {
                if self.change_arrangement(|arrangement| toggle_tab_group(arrangement, &id)) {
                    self.refocus += 1;
                }
                accepted(None)
            }
            WorkspaceRequest::PanelOpened { panel } => {
                self.change_panels(|panels| open_panel(panels, panel));
                accepted(None)
            }
            WorkspaceRequest::PanelClosed { panel } => {
                self.change_panels(|panels| close_panel(panels, panel));
                accepted(None)
            }
            WorkspaceRequest::PanelMoved { panel, edge } => {
                self.change_panels(|panels| move_panel(panels, panel, edge));
                accepted(None)
            }
            WorkspaceRequest::PanelResized { panel, size } => {
                self.change_panels(|panels| resize_panel(panels, panel, size));
                accepted(None)
            }
        }
    }

    fn open_terminal(&mut self, file: Option<ConfigFile>, out: &mut Vec<Outbound>) {
        let command = file.map(|file| {
            let path = match file {
                ConfigFile::Settings => &self.options.settings_path,
                ConfigFile::Keybindings => &self.options.keybindings_path,
            };
            editor_command(path)
        });
        self.open_fresh(command, out);
    }

    fn open_terminal_in(&mut self, tab_group: Option<TabGroupId>, out: &mut Vec<Outbound>) {
        let terminal = (self.options.new_terminal_id)();
        let base = self.base_arrangement();
        if let Some(added) = add_row_to(&base, terminal.clone(), tab_group) {
            self.arrangement = Some(added);
        }
        self.open(terminal, ShellStart::default(), out);
    }

    fn tab_group_created(&mut self, terminal: &TerminalId) -> (bool, Option<TabGroupId>) {
        let id = self.peek_tab_group_id();
        let created = self
            .change_arrangement(|arrangement| create_tab_group(arrangement, terminal, id.clone()));
        if !created {
            return accepted(None);
        }
        self.next_tab_group += 1;
        accepted(Some(id))
    }

    // Refused by the same rule the window greys Fork out with, so a stale click opens nothing rather than something that is not a fork.
    fn fork(&mut self, source: &TerminalId, out: &mut Vec<Outbound>) -> (bool, Option<TabGroupId>) {
        let row = self.rows.get(source).map(|row| &row.shown);
        if !can_fork(row, &self.agents) {
            return refused();
        }
        let Some(arrangement) = &self.arrangement else {
            return refused();
        };
        let Some(index) = locate_row(arrangement, source) else {
            return refused();
        };
        let title_of_each = arrangement.rows.iter().map(|row| row.title.as_str());
        let titles: Vec<&str> = title_of_each.collect();
        let name = fork_name_for(&arrangement.rows[index].title, &titles);
        let Some(shell) = fork_start(&self.sessions, source, &name) else {
            return refused();
        };

        let terminal = (self.options.new_terminal_id)();
        self.change_arrangement(|arrangement| fork_row(arrangement, source, terminal.clone()));
        self.open(terminal, shell, out);
        accepted(None)
    }
}
