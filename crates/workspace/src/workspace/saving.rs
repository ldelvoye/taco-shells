//! The workspace's save, its restore at launch, and the daily sweep of old logs.

use taco_protocol::{Arrangement, Row, TabGroup, TabGroupId, TerminalId};
use taco_rules::{select_row, selected_terminal};

use super::{SWEEP_EVERY_MS, Workspace};
use crate::activity::KEPT_LOG_MS;
use crate::history::History;
use crate::outbound::Outbound;
use crate::save::{Saved, SavedRow, saved_from};
use crate::sessions::AgentSession;
use crate::start::{ShellStart, resume_start};

impl Workspace {
    /// The save as the state now is, or none before the first terminal.
    fn saved_now(&self) -> Option<Saved> {
        let arrangement = self.arrangement.as_ref()?;
        let histories = self.activity.histories();
        let saved = saved_from(
            arrangement,
            &self.directories,
            &self.sessions,
            histories,
            &self.panels,
        );
        Some(saved)
    }

    pub(super) fn sweep_logs(&mut self, now_ms: u64) {
        self.sweep_due = Some(now_ms + SWEEP_EVERY_MS);
        let open = self.open_terminals();
        let storage = self.options.storage.as_mut();
        let changed = self.activity.sweep(storage, &open, now_ms);
        let kept_before = now_ms.saturating_sub(KEPT_LOG_MS);
        storage.sweep_kept(kept_before);
        if changed {
            self.schedule_save(now_ms);
        }
    }

    pub(super) fn schedule_save(&mut self, now_ms: u64) {
        if self.frozen {
            return;
        }
        let saved = self.saved_now();
        self.save.schedule(saved, now_ms);
    }

    pub(super) fn write_save(&mut self, now_ms: u64) {
        if !self.frozen {
            self.sessions.settle_expired(now_ms, &self.busy);
            let saved = self.saved_now();
            self.save.want(saved);
        }
        let storage = self.options.storage.as_mut();
        self.save.write(storage, now_ms);
    }

    /// Rebuilds the saved terminals under their saved ids and opens each where it was. False when the save holds none.
    pub(super) fn restore(&mut self, saved: Saved, now_ms: u64, out: &mut Vec<Outbound>) -> bool {
        if saved.rows.is_empty() {
            return false;
        }
        let minted = saved.tab_groups.iter().map(|_| self.next_tab_group_id());
        let tab_group_ids: Vec<TabGroupId> = minted.collect();

        let (rows, starts) = self.restored_rows(saved.rows, &tab_group_ids, now_ms);

        let records = saved.tab_groups.into_iter().zip(tab_group_ids);
        let tab_groups = records.map(|(record, id)| TabGroup {
            id,
            name: record.name,
            collapsed: record.collapsed,
        });
        let mut arrangement = Arrangement {
            selected: saved.selected,
            rows,
            tab_groups: tab_groups.collect(),
        };
        // the selected row's tab group opens, as selecting it would
        if let Some(selected) = selected_terminal(Some(&arrangement)).cloned()
            && let Some(opened) = select_row(&arrangement, &selected)
        {
            arrangement = opened;
        }
        self.arrangement = Some(arrangement);
        if let Some(panels) = saved.panels {
            self.panels = panels;
        }
        for (terminal, shell) in starts {
            self.open(terminal, shell, out);
        }
        true
    }

    fn restored_rows(
        &mut self,
        saved_rows: Vec<SavedRow>,
        tab_group_ids: &[TabGroupId],
        now_ms: u64,
    ) -> (Vec<Row>, Vec<(TerminalId, ShellStart)>) {
        let mut rows = Vec::new();
        let mut starts = Vec::new();
        for saved_row in saved_rows {
            let already_used = |id: &TerminalId| rows.iter().any(|row: &Row| row.terminal == *id);
            let terminal = match saved_row.id {
                Some(id) if !already_used(&id) => id,
                _ => (self.options.new_terminal_id)(),
            };
            let tab_group = match saved_row.tab_group {
                Some(index) => tab_group_ids.get(index).cloned(),
                None => None,
            };
            rows.push(Row {
                terminal: terminal.clone(),
                title: String::new(),
                tab_group,
            });
            let history = History::from_shown(saved_row.history);
            self.activity.restore_history(&terminal, history);
            let shell =
                self.restored_shell(&terminal, saved_row.directory, saved_row.agent, now_ms);
            starts.push((terminal, shell));
        }
        (rows, starts)
    }

    // Seeded before the shell starts, since the first save can come first.
    fn restored_shell(
        &mut self,
        terminal: &TerminalId,
        directory: Option<String>,
        saved_agent: Option<AgentSession>,
        now_ms: u64,
    ) -> ShellStart {
        let mut agent = None;
        if self.options.agent_activity {
            agent = saved_agent;
        }
        let shell = match &agent {
            Some(agent) => resume_start(agent),
            None => ShellStart {
                directory,
                ..ShellStart::default()
            },
        };
        if let Some(directory) = &shell.directory {
            self.directories.insert(terminal.clone(), directory.clone());
        }
        if let Some(agent) = agent {
            self.sessions.seed(terminal, agent, now_ms);
        }
        shell
    }
}
