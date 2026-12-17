use std::collections::{BTreeMap, BTreeSet};

use taco_agents::{HARNESSES, default_harness, harness_of};
use taco_protocol::{
    ActivityRequest, AgentLabel, Arrangement, DrawnState, HarnessId, HookEvent, OlderBuildCard,
    Panels, RequestReply, RowState, RuntimeCommand, RuntimeReport, TabGroupId, TerminalId,
    TerminalSize, TerminalStart, WorkspaceRequest,
};
use taco_rules::{
    add_row, close_row, default_panels, empty_arrangement, locate_row, rename_row,
    selected_terminal,
};

use crate::activity::Activity;
use crate::agent_map::{AgentMaps, Change, read_map};
use crate::history::SessionKey;
use crate::older_build::{NewerFiles, older_build_card};
use crate::outbound::Outbound;
use crate::rows::{AgentRows, StatusChange, apply_idle_title, apply_on_screen, apply_status};
use crate::save::{SaveScheduler, read_saved};
use crate::sessions::AgentSessions;
use crate::start::ShellStart;
use crate::storage::Storage;
use crate::stored::Stored;

mod asks;
mod finding;
mod hooks;
mod requests;
mod saving;

const INITIAL_SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };
pub(crate) const SWEEP_EVERY_MS: u64 = 24 * 60 * 60 * 1000;

/// What the workspace is given at launch.
pub struct Options {
    pub settings_path: String,
    pub keybindings_path: String,
    /// Mints the id of each new terminal; it must never repeat one from an earlier launch, since restored rows keep theirs.
    pub new_terminal_id: Box<dyn FnMut() -> TerminalId + Send>,
    pub storage: Box<dyn Storage>,
    /// The `restoreOnLaunch` setting: when false, the saved terminals are not reopened.
    pub restore_on_launch: bool,
    /// The `agentActivity` setting: when false, restored terminals open as plain shells and resume no agent.
    pub agent_activity: bool,
    /// The running app's version, as the older-build card names it.
    pub version: String,
    /// The folder kept copies go to, as the older-build card shows it.
    pub kept_folder: String,
}

/// The owner of the arrangement: it applies what the window asks for and what the runtime and the hooks report.
pub struct Workspace {
    options: Options,
    arrangement: Option<Arrangement>,
    rows: AgentRows,
    directories: BTreeMap<TerminalId, String>,
    /// The terminals the runtime has reported started, for the window to attach to.
    started: BTreeSet<TerminalId>,
    raw_titles: BTreeMap<TerminalId, String>,
    sessions: AgentSessions,
    /// The terminals whose shell has left its prompt for a running program.
    busy: BTreeSet<TerminalId>,
    panels: Panels,
    refocus: u64,
    focus_count: u64,
    problem: Option<String>,
    runtime_gone: bool,
    next_tab_group: u64,
    revision: u64,
    published: Option<DrawnState>,
    agents: BTreeMap<HarnessId, AgentLabel>,
    save: SaveScheduler,
    frozen: bool,
    activity: Activity,
    /// When the logs are next swept; none before the launch's sweep, and for the whole run after a failed restore.
    sweep_due: Option<u64>,
    agent_map: AgentMaps,
    /// The card for the first newer files this run found; never updated after, so it does not change under the user.
    older_build: Option<OlderBuildCard>,
}

fn agent_labels() -> BTreeMap<HarnessId, AgentLabel> {
    let labels = HARNESSES.iter().map(|harness| {
        let label = AgentLabel {
            name: harness.name().to_string(),
            forks: harness.forks(),
        };
        (harness.id(), label)
    });
    labels.collect()
}

fn runtime_problem(reason: &str) -> String {
    format!(
        "The terminals stopped because their background process exited ({reason}). Quit and reopen Taco Shells to start again."
    )
}

fn session_key(harness: &HarnessId, session_id: &str) -> SessionKey {
    SessionKey {
        harness: harness.clone(),
        session_id: session_id.to_string(),
    }
}

fn requested_terminal(request: &ActivityRequest) -> Option<&TerminalId> {
    match request {
        ActivityRequest::Watch { terminal } => terminal.as_ref(),
        ActivityRequest::Older { terminal, .. } => Some(terminal),
        ActivityRequest::Body { terminal, .. } => Some(terminal),
    }
}

impl Workspace {
    pub fn new(options: Options) -> Self {
        Workspace {
            options,
            arrangement: None,
            rows: AgentRows::new(),
            directories: BTreeMap::new(),
            started: BTreeSet::new(),
            raw_titles: BTreeMap::new(),
            sessions: AgentSessions::default(),
            busy: BTreeSet::new(),
            panels: default_panels(),
            refocus: 0,
            focus_count: 0,
            problem: None,
            runtime_gone: false,
            next_tab_group: 1,
            revision: 0,
            published: None,
            agents: agent_labels(),
            save: SaveScheduler::default(),
            frozen: false,
            activity: Activity::default(),
            sweep_due: None,
            agent_map: AgentMaps::default(),
            older_build: None,
        }
    }

    /// Reopens the saved terminals, or opens a first one. Called once, after the app can carry what comes out.
    pub fn start(&mut self, now_ms: u64) -> Vec<Outbound> {
        let mut out = Vec::new();
        let mut saved_map = None;
        let mut map_is_newer = false;
        if let Some(text) = self.options.storage.read_agent_map() {
            let outcome = read_map(&text);
            map_is_newer = matches!(outcome, Stored::Newer);
            saved_map = outcome.read();
        }
        self.agent_map = AgentMaps::from_saved(saved_map);
        if map_is_newer {
            self.save_agent_map();
        }
        self.options.storage.delete_terminal_activity();
        let mut saved = None;
        let mut save_is_newer = false;
        if self.options.restore_on_launch
            && let Some(text) = self.options.storage.read_save()
        {
            let outcome = read_saved(&text);
            save_is_newer = matches!(outcome, Stored::Newer);
            saved = outcome.read();
        }
        let found = match (save_is_newer, map_is_newer) {
            (true, true) => Some(NewerFiles::SaveAndAgentMap),
            (true, false) => Some(NewerFiles::Save),
            (false, true) => Some(NewerFiles::AgentMap),
            (false, false) => None,
        };
        if let Some(found) = found {
            self.older_build = Some(self.card_for(found));
        }
        let restored = match saved {
            Some(saved) => self.restore(saved, now_ms, &mut out),
            None => false,
        };
        if !restored {
            self.open_fresh(None, &mut out);
        }
        // a failed restore drops no agent and deletes no log for the whole run, since its save was kept aside and can be put back
        let rows_are_known = restored || !self.options.restore_on_launch;
        if rows_are_known {
            self.drop_orphan_agents();
            self.sweep_logs(now_ms);
        }
        self.finish(now_ms, &mut out);
        out.push(Outbound::AgentMap(self.agent_map.shown()));
        out
    }

    /// When `tick` next has something to do: a save to write, a restored session to forget, or the daily sweep.
    pub fn next_deadline(&self) -> Option<u64> {
        let mut expiry = None;
        let mut sweep = None;
        if !self.frozen {
            expiry = self.sessions.next_expiry();
            sweep = self.sweep_due;
        }
        let deadlines = [self.save.due(), expiry, sweep];
        deadlines.into_iter().flatten().min()
    }

    /// Settles restored sessions whose agent never started again, deletes expired logs once a day, and writes the save once it is due.
    pub fn tick(&mut self, now_ms: u64) {
        let sweep_is_due = self.sweep_due.is_some_and(|due| due <= now_ms);
        if !self.frozen && sweep_is_due {
            self.sweep_logs(now_ms);
        }
        let expiry = self.sessions.next_expiry();
        let expired = expiry.is_some_and(|expiry| expiry <= now_ms);
        if expired && self.sessions.settle_expired(now_ms, &self.busy) {
            self.schedule_save(now_ms);
        }
        let due = self.save.due().is_some_and(|due| due <= now_ms);
        if due {
            self.write_save(now_ms);
        }
    }

    /// The last write at quit, after `freeze`: the terminals as they were when the quit began.
    pub fn flush(&mut self, now_ms: u64) {
        self.write_save(now_ms);
    }

    /// Everything the window draws, as it is now.
    pub fn drawn(&self) -> DrawnState {
        let rows = self.rows.iter().map(|(terminal, row)| {
            let mut shown = row.shown.clone();
            if shown.state != RowState::Needs {
                shown.question = None;
            }
            (terminal.clone(), shown)
        });
        DrawnState {
            revision: self.revision,
            arrangement: self.arrangement.clone(),
            agent_rows: rows.collect(),
            directories: self.directories.clone(),
            started: self.started.clone(),
            refocus: self.refocus,
            focus_count: self.focus_count,
            agents: self.agents.clone(),
            default_agent_name: default_harness().name().to_string(),
            panels: self.panels.clone(),
            problem: self.problem.clone(),
            older_build: self.older_build.clone(),
        }
    }

    fn card_for(&self, found: NewerFiles) -> OlderBuildCard {
        let version = &self.options.version;
        let kept_folder = &self.options.kept_folder;
        older_build_card(found, version, kept_folder)
    }

    pub fn request(
        &mut self,
        request: WorkspaceRequest,
        now_ms: u64,
    ) -> (RequestReply, Vec<Outbound>) {
        let mut out = Vec::new();
        let (ok, tab_group) = self.answer(request, &mut out);
        self.finish(now_ms, &mut out);
        let reply = RequestReply {
            ok,
            tab_group,
            revision: self.revision,
        };
        (reply, out)
    }

    pub fn runtime_report(&mut self, report: RuntimeReport, now_ms: u64) -> Vec<Outbound> {
        let mut out = Vec::new();
        match report {
            RuntimeReport::Started { id, directory } => {
                if self.holds(&id) {
                    self.started.insert(id.clone());
                    self.directories.insert(id, directory);
                }
            }
            RuntimeReport::DirectoryChanged { id, directory } => {
                if self.holds(&id) {
                    self.directories.insert(id, directory);
                }
            }
            RuntimeReport::Exited { id, .. } => self.terminal_exited(&id, &mut out),
            RuntimeReport::Titled { id, title } => self.titled(&id, title, now_ms),
            RuntimeReport::PromptChanged { id, at_prompt } => self.prompt_changed(&id, at_prompt),
            RuntimeReport::ProgramStatus { id, status } => {
                if !self.holds(&id) {
                    return out;
                }
                let arrangement = self.arrangement.as_ref();
                let on_screen = selected_terminal(arrangement) == Some(&id);
                match apply_status(&mut self.rows, &id, &status, on_screen, now_ms) {
                    StatusChange::Started => self.read_title(&id, now_ms),
                    StatusChange::Updated => {}
                    StatusChange::Unchanged => return out,
                }
            }
            RuntimeReport::Submitted { .. } | RuntimeReport::Answer { .. } => {}
        }
        self.finish(now_ms, &mut out);
        out
    }

    fn prompt_changed(&mut self, terminal: &TerminalId, at_prompt: bool) {
        if !self.holds(terminal) {
            return;
        }
        if at_prompt {
            crate::rows::at_prompt(&mut self.rows, terminal);
            self.busy.remove(terminal);
            self.sessions.forget_unheard(terminal);
        } else {
            self.busy.insert(terminal.clone());
        }
    }

    pub fn hook(&mut self, event: HookEvent, now_ms: u64) -> Vec<Outbound> {
        let mut out = Vec::new();
        if self.holds(&event.terminal) {
            let learned = self.agent_map.seen(&event.terminal, &event.pids, now_ms);
            let applied = self.apply_hook(&event.terminal, event.call, now_ms, &mut out);
            let change = learned.max(applied);
            self.publish_agent_map(change, &mut out);
        }
        self.finish(now_ms, &mut out);
        out
    }

    fn current_session(&self, terminal: &TerminalId) -> Option<SessionKey> {
        let session = self.sessions.session_of(terminal)?;
        let key = session_key(&session.harness, &session.session_id);
        Some(key)
    }

    /// What the window asks of Agent Activity: the terminal it shows, and older entries of it.
    pub fn activity(&mut self, request: ActivityRequest) -> Vec<Outbound> {
        let mut held = false;
        let mut current_session = None;
        if let Some(terminal) = requested_terminal(&request) {
            held = self.holds(terminal);
            current_session = self.current_session(terminal);
        }
        let storage = self.options.storage.as_ref();
        self.activity
            .request(storage, request, held, current_session.as_ref())
    }

    /// Closes every terminal and tells the window why; the save is frozen first.
    pub fn runtime_died(&mut self, reason: &str, now_ms: u64) -> Vec<Outbound> {
        let mut out = Vec::new();
        self.freeze();
        self.runtime_gone = true;
        self.problem = Some(runtime_problem(reason));
        let open = self.open_terminals();
        for terminal in &open {
            self.terminal_exited(terminal, &mut out);
        }
        self.finish(now_ms, &mut out);
        out
    }

    /// The start of a quit: from here on nothing changes what is saved, so the terminals closing as the app quits stay in the save.
    pub fn freeze(&mut self) {
        self.frozen = true;
        self.sessions.freeze();
    }

    fn base_arrangement(&self) -> Arrangement {
        match &self.arrangement {
            Some(arrangement) => arrangement.clone(),
            None => empty_arrangement(),
        }
    }

    fn holds(&self, terminal: &TerminalId) -> bool {
        let Some(arrangement) = &self.arrangement else {
            return false;
        };
        locate_row(arrangement, terminal).is_some()
    }

    fn open_terminals(&self) -> Vec<TerminalId> {
        let Some(arrangement) = &self.arrangement else {
            return Vec::new();
        };
        let terminals = arrangement.rows.iter().map(|row| row.terminal.clone());
        terminals.collect()
    }

    /// Applies a change to the arrangement and says whether it changed it. Before the first terminal there is nothing to change.
    fn change_arrangement(
        &mut self,
        change: impl FnOnce(&Arrangement) -> Option<Arrangement>,
    ) -> bool {
        let Some(arrangement) = &self.arrangement else {
            return false;
        };
        let Some(changed) = change(arrangement) else {
            return false;
        };
        self.arrangement = Some(changed);
        true
    }

    fn change_panels(&mut self, change: impl FnOnce(&Panels) -> Option<Panels>) {
        if let Some(changed) = change(&self.panels) {
            self.panels = changed;
        }
    }

    fn open(&self, terminal: TerminalId, shell: ShellStart, out: &mut Vec<Outbound>) {
        let start = TerminalStart {
            id: terminal,
            directory: shell.directory,
            command: shell.command,
            size: INITIAL_SIZE,
        };
        out.push(Outbound::Runtime(RuntimeCommand::Open(start)));
    }

    fn open_fresh(&mut self, command: Option<String>, out: &mut Vec<Outbound>) {
        let terminal = (self.options.new_terminal_id)();
        let base = self.base_arrangement();
        if let Some(added) = add_row(&base, terminal.clone()) {
            self.arrangement = Some(added);
        }
        let shell = ShellStart {
            command,
            ..ShellStart::default()
        };
        self.open(terminal, shell, out);
    }

    fn terminal_exited(&mut self, terminal: &TerminalId, out: &mut Vec<Outbound>) {
        self.activity.terminal_exited(terminal);
        if !self.frozen {
            let change = self.agent_map.terminal_closed(terminal);
            self.publish_agent_map(change, out);
        }
        self.started.remove(terminal);
        self.busy.remove(terminal);
        self.sessions.forget(terminal);
        self.directories.remove(terminal);
        self.raw_titles.remove(terminal);
        self.rows.remove(terminal);
        self.change_arrangement(|arrangement| close_row(arrangement, terminal));
    }

    fn titled(&mut self, terminal: &TerminalId, title: String, now_ms: u64) {
        if !self.holds(terminal) {
            return;
        }
        self.raw_titles.insert(terminal.clone(), title);
        self.read_title(terminal, now_ms);
    }

    // A title can arrive before the agent's start, so the last one is read again when an agent starts.
    fn read_title(&mut self, terminal: &TerminalId, now_ms: u64) {
        let Some(raw) = self.raw_titles.get(terminal).cloned() else {
            return;
        };
        let agent = match self.rows.get_mut(terminal) {
            Some(row) => {
                let arrangement = self.arrangement.as_ref();
                let on_screen = selected_terminal(arrangement) == Some(terminal);
                row.title_changed(&raw, on_screen, now_ms);
                harness_of(&row.shown.harness.0)
            }
            None => None,
        };
        let Some(harness) = agent else {
            self.change_arrangement(|arrangement| rename_row(arrangement, terminal, &raw));
            return;
        };
        let read = harness.title_of(&raw);
        self.change_arrangement(|arrangement| rename_row(arrangement, terminal, &read.name));
        if read.idle {
            apply_idle_title(&mut self.rows, terminal, now_ms);
        }
    }

    fn drop_orphan_agents(&mut self) {
        let open = self.open_terminals();
        let held: BTreeSet<TerminalId> = open.into_iter().collect();
        let change = self.agent_map.keep_only(&held);
        if change == Change::Shaped {
            self.save_agent_map();
        }
    }

    fn save_agent_map(&mut self) {
        let Some(text) = self.agent_map.saved_text() else {
            return;
        };
        self.options.storage.write_agent_map(&text);
    }

    fn publish_agent_map(&mut self, change: Change, out: &mut Vec<Outbound>) {
        if change == Change::None {
            return;
        }
        if change == Change::Shaped {
            self.save_agent_map();
        }
        out.push(Outbound::AgentMap(self.agent_map.shown()));
    }

    // Every input ends here: what follows from the selection, and a publish only when the state changed.
    fn finish(&mut self, now_ms: u64, out: &mut Vec<Outbound>) {
        let selected = selected_terminal(self.arrangement.as_ref()).cloned();
        apply_on_screen(&mut self.rows, selected.as_ref(), now_ms);

        self.schedule_save(now_ms);

        let kept_newer_states = self
            .activity
            .keep_newer_states(self.options.storage.as_mut());
        if kept_newer_states && self.older_build.is_none() {
            self.older_build = Some(self.card_for(NewerFiles::Session));
        }

        // drawn() carries the current revision, which is the published one's, so equal means unchanged
        let mut state = self.drawn();
        if self.published.as_ref() == Some(&state) {
            return;
        }
        self.revision += 1;
        state.revision = self.revision;
        self.published = Some(state.clone());
        out.push(Outbound::State(state));
    }

    fn peek_tab_group_id(&self) -> TabGroupId {
        TabGroupId(format!("tab-group-{}", self.next_tab_group))
    }

    fn next_tab_group_id(&mut self) -> TabGroupId {
        let id = self.peek_tab_group_id();
        self.next_tab_group += 1;
        id
    }
}
