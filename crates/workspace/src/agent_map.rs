use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;
use taco_agents::{EntryRead, StepContext};
use taco_protocol::{
    AgentMap, MapAgent, MapSubagent, MapTalk, Peer, RECENT_STEPS, Step, TerminalId, is_gone,
};

use self::talks::{Moment, Talks};
use crate::stored::Stored;

mod talks;

// Calls from one agent this close together are one batch.
const BATCH_WINDOW_MS: u64 = 2_000;
// A terminal keeps this many subagents, the oldest stopped ones going first.
const KEPT_SUBAGENTS: usize = 200;
// The version a map is saved under and read back by.
const MAP_VERSION: u64 = 3;
// The kind a call that names none stands for.
const DEFAULT_KIND: &str = "general-purpose";
// What a subagent calls its own agent when it sends it a message.
const MAIN_AGENT_NAME: &str = "main";

/// What a read did to the map, least first, so the greater of two changes is the one to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Change {
    /// The map is as it was.
    None,
    /// Only a count moved: send the map, do not save it.
    Counted,
    /// The shape changed: send the map and save it.
    Shaped,
}

struct QueuedCall {
    call: String,
    caller: Option<String>,
    kind: Option<String>,
    description: Option<String>,
    brief: Option<String>,
    batch: u32,
}

struct Naming {
    description: Option<String>,
    brief: Option<String>,
    finished: bool,
}

#[derive(Default)]
struct Batches {
    next: u32,
    latest: BTreeMap<Option<String>, (u64, u32)>,
}

#[derive(Default)]
struct TerminalAgents {
    subagents: Vec<MapSubagent>,
    /// Calls no subagent has claimed yet.
    calls: Vec<QueuedCall>,
    /// Subagents that began before their call arrived.
    waiting: Vec<String>,
    batches: Batches,
    ticks: u64,
    last_prompt_turn: Option<String>,
}

#[derive(Serialize)]
struct StoredMap {
    version: u64,
    map: AgentMap,
}

/// Every terminal's subagents and talks, and what is needed to fold the next read into them.
#[derive(Default)]
pub(crate) struct AgentMaps {
    terminals: BTreeMap<TerminalId, TerminalAgents>,
    talks: Talks,
}

fn shaped_if(moved: bool) -> Change {
    if moved {
        return Change::Shaped;
    }
    Change::None
}

fn kind_name(kind: Option<&str>) -> &str {
    if let Some(kind) = kind {
        return kind;
    }
    DEFAULT_KIND
}

// The oldest of the wanted kind, else the oldest of any kind: a call and a start are paired by order.
fn pick_by_kind(kinds: &[Option<String>], wanted: Option<&str>) -> Option<usize> {
    if kinds.is_empty() {
        return None;
    }
    let wanted = kind_name(wanted);
    let same = kinds
        .iter()
        .position(|kind| kind_name(kind.as_deref()) == wanted);
    if let Some(index) = same {
        return Some(index);
    }
    Some(0)
}

fn new_subagent(id: &str, kind: Option<String>, now_ms: u64) -> MapSubagent {
    MapSubagent {
        id: id.to_string(),
        parent: None,
        description: None,
        brief: None,
        kind,
        batch: 0,
        running: true,
        steps: 0,
        recent_steps: Vec::new(),
        report: None,
        started_ms: now_ms,
        stopped_ms: None,
        finished_tick: None,
    }
}

fn apply_call(subagent: &mut MapSubagent, call: QueuedCall) {
    subagent.parent = call.caller;
    subagent.description = call.description;
    subagent.brief = call.brief;
    subagent.batch = call.batch;
    if subagent.kind.is_none() {
        subagent.kind = call.kind;
    }
}

fn apply_naming_texts(subagent: &mut MapSubagent, naming: Naming) {
    if naming.description.is_some() {
        subagent.description = naming.description;
    }
    if naming.brief.is_some() {
        subagent.brief = naming.brief;
    }
}

fn stop(subagent: &mut MapSubagent, now_ms: u64, ticks: u64) -> bool {
    if !subagent.running {
        return false;
    }
    subagent.running = false;
    subagent.stopped_ms = Some(now_ms);
    subagent.finished_tick = Some(ticks);
    true
}

fn restored(mut subagents: Vec<MapSubagent>, ticks: u64) -> TerminalAgents {
    // nothing will ever report the end of a subagent from an earlier launch
    for subagent in &mut subagents {
        let started = subagent.started_ms;
        stop(subagent, started, ticks);
    }
    let newest = subagents.iter().map(|subagent| subagent.batch).max();
    let mut batches = Batches::default();
    if let Some(newest) = newest {
        batches.next = newest + 1;
    }
    TerminalAgents {
        subagents,
        batches,
        ticks,
        ..TerminalAgents::default()
    }
}

pub(crate) fn read_stored(text: &str) -> Stored<AgentMap> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Stored::Unreadable;
    };
    let Some(version_field) = value.get("version") else {
        return Stored::Unreadable;
    };
    let Some(version) = version_field.as_u64() else {
        return Stored::Unreadable;
    };
    match version {
        MAP_VERSION => {
            let Some(map_field) = value.get("map") else {
                return Stored::Unreadable;
            };
            let map = map_field.clone();
            let Ok(read) = serde_json::from_value(map) else {
                return Stored::Unreadable;
            };
            Stored::Read(read)
        }
        newer if newer > MAP_VERSION => Stored::Newer,
        _ => Stored::Unreadable,
    }
}

/// The subagents not yet gone, with every caller above one of them, so no shown line loses its caller's end.
fn shown_ids(subagents: &[MapSubagent], ticks: u64) -> BTreeSet<String> {
    let mut shown = BTreeSet::new();
    let mut parents = BTreeMap::new();
    for subagent in subagents {
        if !is_gone(subagent.strength(ticks)) {
            shown.insert(subagent.id.clone());
        }
        if let Some(parent) = &subagent.parent {
            parents.insert(subagent.id.clone(), parent.clone());
        }
    }
    let live: Vec<String> = shown.iter().cloned().collect();
    for id in live {
        let mut next = parents.get(&id).cloned();
        while let Some(parent) = next {
            if !shown.insert(parent.clone()) {
                break;
            }
            next = parents.get(&parent).cloned();
        }
    }
    shown
}

impl Batches {
    fn batch_for(&mut self, caller: &Option<String>, now_ms: u64) -> (u32, bool) {
        let joined = self.joined(caller, now_ms);
        let Some(batch) = joined else {
            let opened = self.next;
            self.next += 1;
            self.latest.insert(caller.clone(), (now_ms, opened));
            return (opened, true);
        };
        self.latest.insert(caller.clone(), (now_ms, batch));
        (batch, false)
    }

    fn joined(&self, caller: &Option<String>, now_ms: u64) -> Option<u32> {
        let (at_ms, batch) = self.latest.get(caller).copied()?;
        if now_ms.saturating_sub(at_ms) < BATCH_WINDOW_MS {
            return Some(batch);
        }
        None
    }
}

impl TerminalAgents {
    fn index_of(&self, agent: &str) -> Option<usize> {
        self.subagents
            .iter()
            .position(|subagent| subagent.id == agent)
    }

    fn waiting_kinds(&self) -> Vec<Option<String>> {
        let mut kinds = Vec::new();
        for id in &self.waiting {
            let found = self.subagents.iter().find(|subagent| subagent.id == *id);
            match found {
                Some(subagent) => kinds.push(subagent.kind.clone()),
                None => kinds.push(None),
            }
        }
        kinds
    }

    fn stop_waiting(&mut self, agent: &str) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|id| id != agent);
        self.waiting.len() != before
    }

    fn take_call(&mut self, call: Option<&str>) -> Option<QueuedCall> {
        let call = call?;
        let position = self.calls.iter().position(|queued| queued.call == call)?;
        Some(self.calls.remove(position))
    }

    fn add(&mut self, subagent: MapSubagent) {
        if self.subagents.len() >= KEPT_SUBAGENTS {
            let oldest_stopped = self.subagents.iter().position(|kept| !kept.running);
            let mut index = 0;
            if let Some(stopped) = oldest_stopped {
                index = stopped;
            }
            let gone = self.subagents.remove(index);
            self.stop_waiting(&gone.id);
        }
        self.subagents.push(subagent);
    }

    fn join_or_open_batch(&mut self, caller: &Option<String>, now_ms: u64) -> (u32, bool) {
        let (batch, opened) = self.batches.batch_for(caller, now_ms);
        if opened {
            self.ticks += 1;
        }
        (batch, opened)
    }

    fn asked(&mut self, turn: Option<&str>) -> Change {
        let repeated = turn.is_some() && self.last_prompt_turn.as_deref() == turn;
        if repeated {
            return Change::None;
        }
        self.last_prompt_turn = turn.map(str::to_string);
        self.ticks += 1;
        Change::Shaped
    }

    fn called(&mut self, mut call: QueuedCall, now_ms: u64) -> Change {
        let (batch, opened) = self.join_or_open_batch(&call.caller, now_ms);
        call.batch = batch;
        let kinds = self.waiting_kinds();
        let picked = pick_by_kind(&kinds, call.kind.as_deref());
        let Some(position) = picked else {
            self.calls.push(call);
            return shaped_if(opened);
        };
        let agent = self.waiting.remove(position);
        if let Some(index) = self.index_of(&agent) {
            apply_call(&mut self.subagents[index], call);
        }
        Change::Shaped
    }

    fn began(&mut self, agent: &str, kind: Option<String>, now_ms: u64) -> Change {
        if let Some(index) = self.index_of(agent) {
            return self.resumed(index);
        }
        let mut subagent = new_subagent(agent, kind.clone(), now_ms);
        let kinds: Vec<Option<String>> = self.calls.iter().map(|call| call.kind.clone()).collect();
        let picked = pick_by_kind(&kinds, kind.as_deref());
        if let Some(position) = picked {
            let call = self.calls.remove(position);
            apply_call(&mut subagent, call);
        } else {
            let (batch, _) = self.join_or_open_batch(&None, now_ms);
            subagent.batch = batch;
            self.waiting.push(agent.to_string());
        }
        self.add(subagent);
        Change::Shaped
    }

    fn resumed(&mut self, index: usize) -> Change {
        let subagent = &mut self.subagents[index];
        if subagent.running {
            return Change::None;
        }
        subagent.running = true;
        subagent.stopped_ms = None;
        subagent.finished_tick = None;
        Change::Shaped
    }

    fn named(&mut self, agent: &str, call: Option<&str>, naming: Naming, now_ms: u64) -> Change {
        let queued = self.take_call(call);
        let Some(index) = self.index_of(agent) else {
            self.add_named(agent, queued, naming, now_ms);
            return Change::Shaped;
        };
        let before = self.subagents[index].clone();
        let was_waiting = self.stop_waiting(agent);
        let ticks = self.ticks;
        let subagent = &mut self.subagents[index];
        if was_waiting && let Some(call) = queued {
            apply_call(subagent, call);
        }
        let finished = naming.finished;
        apply_naming_texts(subagent, naming);
        if finished {
            stop(subagent, now_ms, ticks);
        }
        let moved = *subagent != before;
        shaped_if(moved)
    }

    fn add_named(&mut self, agent: &str, queued: Option<QueuedCall>, naming: Naming, now_ms: u64) {
        let mut subagent = new_subagent(agent, None, now_ms);
        if let Some(call) = queued {
            apply_call(&mut subagent, call);
        } else {
            let (batch, _) = self.join_or_open_batch(&None, now_ms);
            subagent.batch = batch;
        }
        let finished = naming.finished;
        apply_naming_texts(&mut subagent, naming);
        if finished {
            stop(&mut subagent, now_ms, self.ticks);
        }
        self.add(subagent);
    }

    fn ended(&mut self, agent: &str, report: Option<String>, now_ms: u64) -> Change {
        let Some(index) = self.index_of(agent) else {
            return Change::None;
        };
        self.stop_waiting(agent);
        let ticks = self.ticks;
        let subagent = &mut self.subagents[index];
        let mut moved = stop(subagent, now_ms, ticks);
        if report.is_some() && subagent.report != report {
            subagent.report = report;
            moved = true;
        }
        shaped_if(moved)
    }

    fn reported(&mut self, agent: &str, text: &str, now_ms: u64) -> Change {
        let Some(index) = self.index_of(agent) else {
            return Change::None;
        };
        self.stop_waiting(agent);
        let ticks = self.ticks;
        let subagent = &mut self.subagents[index];
        let mut moved = false;
        if subagent.report.is_none() {
            subagent.report = Some(text.to_string());
            moved = true;
        }
        if stop(subagent, now_ms, ticks) {
            moved = true;
        }
        shaped_if(moved)
    }

    fn stepped(&mut self, agent: &str, step: &Step) -> Change {
        let Some(index) = self.index_of(agent) else {
            return Change::None;
        };
        let subagent = &mut self.subagents[index];
        subagent.steps += 1;
        subagent.recent_steps.push(step.clone());
        let excess = subagent.recent_steps.len().saturating_sub(RECENT_STEPS);
        subagent.recent_steps.drain(..excess);
        Change::Counted
    }

    fn end_session(&mut self, now_ms: u64) -> Change {
        let mut stopped = false;
        let ticks = self.ticks;
        for subagent in &mut self.subagents {
            if stop(subagent, now_ms, ticks) {
                stopped = true;
            }
        }
        self.calls.clear();
        self.waiting.clear();
        shaped_if(stopped)
    }
}

impl AgentMaps {
    /// The map a saved text holds, with what was running stopped; empty for a text this build cannot read.
    pub(crate) fn from_saved(text: Option<&str>) -> AgentMaps {
        let Some(text) = text else {
            return AgentMaps::default();
        };
        let Some(map) = read_stored(text).read() else {
            return AgentMaps::default();
        };
        let AgentMap {
            agents,
            talks,
            ticks,
        } = map;
        let mut terminals = BTreeMap::new();
        for agent in agents {
            let found = ticks.get(&agent.terminal);
            let counted = found.copied().unwrap_or(0);
            terminals.insert(agent.terminal, restored(agent.subagents, counted));
        }
        for (terminal, counted) in ticks {
            let talks_only = || TerminalAgents {
                ticks: counted,
                ..TerminalAgents::default()
            };
            terminals.entry(terminal).or_insert_with(talks_only);
        }
        AgentMaps {
            terminals,
            talks: Talks::from_saved(talks),
        }
    }

    /// Folds one read of a hook's payload from a terminal into the map.
    pub(crate) fn read(&mut self, terminal: &TerminalId, read: &EntryRead, now_ms: u64) -> Change {
        match read {
            EntryRead::MessageIn {
                from, pid, text, ..
            } => {
                let moment = self.tick_for_message(terminal, now_ms);
                self.talks.message_in(terminal, from, *pid, text, moment);
                Change::Shaped
            }
            EntryRead::MessageOut {
                to,
                pid,
                text,
                summary,
                context,
            } => {
                if self.is_within_one_agent(terminal, to, context) {
                    return Change::None;
                }
                let summary = summary.as_deref();
                let moment = self.tick_for_message(terminal, now_ms);
                self.talks
                    .message_out(terminal, to, *pid, text, summary, moment);
                Change::Shaped
            }
            _ => self.read_subagents(terminal, read, now_ms),
        }
    }

    /// Notes the process ids a terminal's hook carried; shaped when that placed a message between two terminals.
    pub(crate) fn seen(&mut self, terminal: &TerminalId, pids: &[u32], now_ms: u64) -> Change {
        self.talks.seen(terminal, pids, now_ms)
    }

    /// Stops every subagent a terminal still has running.
    pub(crate) fn session_ended(&mut self, terminal: &TerminalId, now_ms: u64) -> Change {
        let Some(agents) = self.terminals.get_mut(terminal) else {
            return Change::None;
        };
        agents.end_session(now_ms)
    }

    /// Removes a closed terminal's subagents and talks, and what was learned about it.
    pub(crate) fn terminal_closed(&mut self, terminal: &TerminalId) -> Change {
        let removed = self.terminals.remove(terminal);
        let had_state =
            removed.is_some_and(|agents| !agents.subagents.is_empty() || agents.ticks > 0);
        let had_talks = self.talks.forget(terminal);
        let moved = had_state || had_talks;
        shaped_if(moved)
    }

    /// Drops every terminal that is not held.
    pub(crate) fn keep_only(&mut self, held: &BTreeSet<TerminalId>) -> Change {
        let mut known: BTreeSet<TerminalId> = self.terminals.keys().cloned().collect();
        known.extend(self.talks.terminals());
        let mut change = Change::None;
        for terminal in known.difference(held) {
            let closed = self.terminal_closed(terminal);
            change = change.max(closed);
        }
        change
    }

    /// The map as the window draws it: the lines that have not faded away, on terminals that still have a subagent.
    pub(crate) fn shown(&self) -> AgentMap {
        let stored = self.stored();
        let mut agents = Vec::new();
        for agent in &stored.agents {
            let ticks = stored.ticks_of(&agent.terminal);
            let ids = shown_ids(&agent.subagents, ticks);
            let subagents: Vec<MapSubagent> = agent
                .subagents
                .iter()
                .filter(|subagent| ids.contains(&subagent.id))
                .cloned()
                .collect();
            if subagents.is_empty() {
                continue;
            }
            agents.push(MapAgent {
                terminal: agent.terminal.clone(),
                subagents,
            });
        }
        let talks: Vec<MapTalk> = stored
            .talks
            .iter()
            .filter(|talk| !is_gone(talk.strength(&stored)))
            .cloned()
            .collect();
        AgentMap {
            agents,
            talks,
            ticks: stored.ticks,
        }
    }

    /// The whole map as it is stored, faded lines included; none when it cannot be written out.
    pub(crate) fn saved_text(&self) -> Option<String> {
        let stored = StoredMap {
            version: MAP_VERSION,
            map: self.stored(),
        };
        serde_json::to_string(&stored).ok()
    }

    fn stored(&self) -> AgentMap {
        let mut agents = Vec::new();
        let mut ticks = BTreeMap::new();
        for (terminal, held) in &self.terminals {
            if held.ticks > 0 {
                ticks.insert(terminal.clone(), held.ticks);
            }
            if held.subagents.is_empty() {
                continue;
            }
            agents.push(MapAgent {
                terminal: terminal.clone(),
                subagents: held.subagents.clone(),
            });
        }
        AgentMap {
            agents,
            talks: self.talks.stored(),
            ticks,
        }
    }

    fn tick_for_message(&mut self, terminal: &TerminalId, now_ms: u64) -> Moment {
        let agents = self.terminals.entry(terminal.clone()).or_default();
        agents.ticks += 1;
        Moment {
            tick: agents.ticks,
            now_ms,
        }
    }

    fn is_within_one_agent(&self, terminal: &TerminalId, to: &Peer, context: &StepContext) -> bool {
        let agents = self.terminals.get(terminal);
        let from_a_subagent = context.agent.is_some();
        let labels = [to.name.as_deref(), to.address.as_deref()];
        let given: Vec<&str> = labels.into_iter().flatten().collect();
        for label in given {
            let to_main = from_a_subagent && label == MAIN_AGENT_NAME;
            let to_own_subagent = agents.is_some_and(|agents| agents.index_of(label).is_some());
            if to_main || to_own_subagent {
                return true;
            }
        }
        false
    }

    fn read_subagents(&mut self, terminal: &TerminalId, read: &EntryRead, now_ms: u64) -> Change {
        let agents = self.terminals.entry(terminal.clone()).or_default();
        match read {
            EntryRead::SubagentCalled {
                call,
                caller,
                kind,
                description,
                brief,
            } => {
                let queued = QueuedCall {
                    call: call.clone(),
                    caller: caller.clone(),
                    kind: kind.clone(),
                    description: description.clone(),
                    brief: brief.clone(),
                    batch: 0,
                };
                agents.called(queued, now_ms)
            }
            EntryRead::Asked { turn, .. } => agents.asked(turn.as_deref()),
            EntryRead::SubagentBegan { agent, kind } => agents.began(agent, kind.clone(), now_ms),
            EntryRead::SubagentNamed {
                agent,
                call,
                description,
                brief,
                finished,
            } => {
                let naming = Naming {
                    description: description.clone(),
                    brief: brief.clone(),
                    finished: *finished,
                };
                agents.named(agent, call.as_deref(), naming, now_ms)
            }
            EntryRead::SubagentEnded { agent, report } => {
                agents.ended(agent, report.clone(), now_ms)
            }
            EntryRead::SubagentReport {
                agent: Some(agent),
                text,
                ..
            } => agents.reported(agent, text, now_ms),
            EntryRead::Step {
                step,
                context: StepContext {
                    agent: Some(agent), ..
                },
            } => agents.stepped(agent, step),
            _ => Change::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use taco_agents::{CUT_MARK, EntryRead, StepContext};
    use taco_protocol::{
        AgentMap, MapMessage, MapPeer, MapSubagent, MapTalk, Peer, Step, TerminalId,
    };

    use super::{AgentMaps, Change, read_stored};
    use crate::stored::Stored;

    const STORED_MAP: &str = r#"{"version":3,"map":{"agents":[{"terminal":"t1","subagents":[{"id":"s1","parent":null,"description":"running one","brief":null,"kind":null,"batch":0,"running":true,"steps":0,"recent_steps":[],"report":null,"started_ms":100,"stopped_ms":null,"finished_tick":null},{"id":"s2","parent":null,"description":"stopped one","brief":null,"kind":null,"batch":1,"running":false,"steps":1,"recent_steps":[{"Did":{"tool":"Bash","summary":"ls","failed":null}}],"report":null,"started_ms":5000,"stopped_ms":5000,"finished_tick":2}]}],"talks":[{"terminal":"t1","peer":{"Terminal":"t2"},"messages":[{"at_ms":6000,"from_terminal":true,"text":"hello","summary":"Greet code-b","terminal_tick":3,"peer_tick":1}]},{"terminal":"t1","peer":{"Outside":"stranger"},"messages":[{"at_ms":6200,"from_terminal":false,"text":"ping","summary":null,"terminal_tick":4,"peer_tick":null}]}],"ticks":{"t1":4,"t2":1}}}"#;

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    fn peer(name: Option<&str>, address: Option<&str>) -> Peer {
        Peer {
            name: name.map(str::to_string),
            address: address.map(str::to_string),
        }
    }

    fn called(
        call: &str,
        caller: Option<&str>,
        kind: Option<&str>,
        description: &str,
    ) -> EntryRead {
        EntryRead::SubagentCalled {
            call: call.to_string(),
            caller: caller.map(str::to_string),
            kind: kind.map(str::to_string),
            description: some(description),
            brief: Some(format!("brief of {description}")),
        }
    }

    fn began(agent: &str, kind: Option<&str>) -> EntryRead {
        EntryRead::SubagentBegan {
            agent: agent.to_string(),
            kind: kind.map(str::to_string),
        }
    }

    fn named(
        agent: &str,
        call: Option<&str>,
        description: Option<&str>,
        finished: bool,
    ) -> EntryRead {
        EntryRead::SubagentNamed {
            agent: agent.to_string(),
            call: call.map(str::to_string),
            description: description.map(str::to_string),
            brief: None,
            finished,
        }
    }

    fn ended(agent: &str, report: Option<&str>) -> EntryRead {
        EntryRead::SubagentEnded {
            agent: agent.to_string(),
            report: report.map(str::to_string),
        }
    }

    fn reported(agent: &str, text: &str) -> EntryRead {
        EntryRead::SubagentReport {
            agent: some(agent),
            text: text.to_string(),
            turn: None,
        }
    }

    fn stepped(agent: Option<&str>, summary: &str) -> EntryRead {
        let step = Step::Did {
            tool: "Bash".to_string(),
            summary: summary.to_string(),
            failed: None,
        };
        let context = StepContext {
            turn: None,
            agent: agent.map(str::to_string),
        };
        EntryRead::Step { step, context }
    }

    fn address(pid: u32) -> String {
        format!("uds:/tmp/cc-socks/{pid}.sock")
    }

    fn sent_by(agent: Option<&str>, to: Peer, text: &str) -> EntryRead {
        let context = StepContext {
            turn: None,
            agent: agent.map(str::to_string),
        };
        EntryRead::MessageOut {
            to,
            pid: None,
            text: text.to_string(),
            summary: None,
            context,
        }
    }

    fn sent(to: Peer, text: &str) -> EntryRead {
        sent_by(None, to, text)
    }

    fn sent_to(pid: u32, text: &str, summary: Option<&str>) -> EntryRead {
        let to_address = address(pid);
        EntryRead::MessageOut {
            to: peer(None, Some(&to_address)),
            pid: Some(pid),
            text: text.to_string(),
            summary: summary.map(str::to_string),
            context: StepContext::default(),
        }
    }

    fn received(from: Peer, text: &str) -> EntryRead {
        EntryRead::MessageIn {
            from,
            pid: None,
            text: text.to_string(),
            turn: None,
        }
    }

    fn received_from(name: &str, pid: u32, text: &str) -> EntryRead {
        let from_address = address(pid);
        EntryRead::MessageIn {
            from: peer(Some(name), Some(&from_address)),
            pid: Some(pid),
            text: text.to_string(),
            turn: None,
        }
    }

    fn asked(turn: &str) -> EntryRead {
        EntryRead::Asked {
            text: "go".to_string(),
            turn: some(turn),
        }
    }

    fn ticks(maps: &AgentMaps, name: &str) -> u64 {
        maps.stored().ticks_of(&terminal(name))
    }

    fn prompt(maps: &mut AgentMaps, name: &str, count: usize) {
        let id = terminal(name);
        for _ in 0..count {
            let turn = format!("turn-{}", ticks(maps, name));
            maps.read(&id, &asked(&turn), 0);
        }
    }

    fn shown_subagents(maps: &AgentMaps) -> Vec<String> {
        let agents = maps.shown().agents;
        let mut ids = Vec::new();
        for agent in agents {
            ids.extend(agent.subagents.into_iter().map(|subagent| subagent.id));
        }
        ids
    }

    fn texts(talk: &MapTalk) -> Vec<&str> {
        let messages = talk.messages.iter();
        messages.map(|message| message.text.as_str()).collect()
    }

    fn subagent(maps: &AgentMaps, terminal_name: &str, id: &str) -> MapSubagent {
        let shown = maps.shown();
        let wanted = terminal(terminal_name);
        let agent = shown
            .agents
            .into_iter()
            .find(|agent| agent.terminal == wanted);
        let subagents = agent.expect("the terminal has an agent").subagents;
        let found = subagents.into_iter().find(|subagent| subagent.id == id);
        found.expect("the subagent is on the map")
    }

    fn talk_of(maps: &AgentMaps, first: &str, peer: MapPeer) -> MapTalk {
        let shown = maps.shown();
        let wanted = terminal(first);
        let found = shown
            .talks
            .into_iter()
            .find(|talk| talk.terminal == wanted && talk.peer == peer);
        found.expect("the talk is on the map")
    }

    #[test]
    fn a_foreground_subagent_is_called_begins_works_ends_and_is_named() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");

        let call = called("call-1", None, Some("general-purpose"), "fg probe");
        assert_eq!(maps.read(&t1, &call, 0), Change::Shaped);
        let begin = began("a1", Some("general-purpose"));
        assert_eq!(maps.read(&t1, &begin, 100), Change::Shaped);
        let working = subagent(&maps, "t1", "a1");
        assert_eq!(working.description, some("fg probe"));
        assert_eq!(working.brief, some("brief of fg probe"));
        assert_eq!(working.parent, None);
        assert!(working.running);

        assert_eq!(
            maps.read(&t1, &stepped(Some("a1"), "step 1"), 200),
            Change::Counted
        );
        assert_eq!(
            maps.read(&t1, &stepped(Some("a1"), "step 2"), 300),
            Change::Counted
        );
        let stepping = subagent(&maps, "t1", "a1");
        assert_eq!(stepping.steps, 2);
        assert_eq!(stepping.recent_steps.len(), 2);

        for number in 3..=9 {
            let step = stepped(Some("a1"), &format!("step {number}"));
            maps.read(&t1, &step, 300);
        }
        let busy = subagent(&maps, "t1", "a1");
        assert_eq!(busy.steps, 9);
        let summaries: Vec<String> = busy
            .recent_steps
            .iter()
            .map(|step| match step {
                Step::Did { summary, .. } => summary.clone(),
                Step::Changed { path, .. } => path.clone(),
            })
            .collect();
        assert_eq!(summaries.len(), 8);
        assert_eq!(summaries[0], "step 2");
        assert_eq!(summaries[7], "step 9");

        let end = ended("a1", Some("all done"));
        assert_eq!(maps.read(&t1, &end, 900), Change::Shaped);
        let done = subagent(&maps, "t1", "a1");
        assert!(!done.running);
        assert_eq!(done.report, some("all done"));
        assert_eq!(done.stopped_ms, Some(900));

        let name = named("a1", some("call-1").as_deref(), Some("fg probe"), true);
        assert_eq!(maps.read(&t1, &name, 950), Change::None);
        assert_eq!(subagent(&maps, "t1", "a1"), done);

        let t2 = terminal("t2");
        let main_step = stepped(None, "main agent");
        assert_eq!(maps.read(&t2, &main_step, 1_000), Change::None);
        let shown = maps.shown();
        assert!(shown.agents.iter().all(|agent| agent.terminal != t2));
    }

    #[test]
    fn a_start_that_arrives_before_its_call_waits_and_types_pick_the_right_call() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");

        maps.read(&t1, &began("w1", Some("general-purpose")), 0);
        let waiting = subagent(&maps, "t1", "w1");
        assert_eq!(waiting.description, None);
        assert_eq!(waiting.parent, None);
        maps.read(&t1, &called("c1", None, None, "late name"), 50);
        let named_late = subagent(&maps, "t1", "w1");
        assert_eq!(named_late.description, some("late name"));
        assert_eq!(named_late.brief, some("brief of late name"));

        maps.read(
            &t1,
            &called("c2", None, Some("Explore"), "explore job"),
            10_000,
        );
        maps.read(&t1, &called("c3", None, None, "plain job"), 10_100);
        maps.read(&t1, &began("a3", Some("general-purpose")), 10_200);
        let by_type = subagent(&maps, "t1", "a3");
        assert_eq!(
            by_type.description,
            some("plain job"),
            "the older Explore call is passed over"
        );
        maps.read(&t1, &began("a4", Some("Plan")), 10_300);
        let by_age = subagent(&maps, "t1", "a4");
        assert_eq!(
            by_age.description,
            some("explore job"),
            "no type matches, so the oldest"
        );

        let correction = named("a3", some("c3").as_deref(), Some("corrected"), false);
        assert_eq!(maps.read(&t1, &correction, 10_400), Change::Shaped);
        let corrected = subagent(&maps, "t1", "a3");
        assert_eq!(corrected.description, some("corrected"));
    }

    #[test]
    fn calls_within_two_seconds_share_a_batch_and_a_subagents_own_call_makes_it_the_parent() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");

        for (number, at_ms) in [(1, 0), (2, 500), (3, 1_900), (4, 4_500)] {
            let call = called(&format!("c{number}"), None, None, "job");
            maps.read(&t1, &call, at_ms);
        }
        for number in 1..=4 {
            let begin = began(&format!("a{number}"), None);
            maps.read(&t1, &begin, 5_000);
        }
        let batches: Vec<u32> = (1..=4)
            .map(|number| subagent(&maps, "t1", &format!("a{number}")).batch)
            .collect();
        assert_eq!(batches[0], batches[1]);
        assert_eq!(batches[1], batches[2]);
        assert_eq!(batches[3], batches[2] + 1);

        maps.read(&t1, &called("c5", Some("a1"), None, "inner job"), 4_600);
        maps.read(&t1, &began("a5", None), 5_100);
        let inner = subagent(&maps, "t1", "a5");
        assert_eq!(inner.parent, some("a1"));
        assert_ne!(
            inner.batch, batches[3],
            "not batched with the main agent's calls"
        );
    }

    #[test]
    fn a_shell_with_the_old_plugin_still_shows_its_subagents() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");

        let launched = named("b1", None, Some("bg job"), false);
        assert_eq!(maps.read(&t1, &launched, 100), Change::Shaped);
        let running = subagent(&maps, "t1", "b1");
        assert!(running.running);
        assert_eq!(running.description, some("bg job"));

        assert_eq!(
            maps.read(&t1, &reported("b1", "result"), 900),
            Change::Shaped
        );
        let stopped = subagent(&maps, "t1", "b1");
        assert!(!stopped.running);
        assert_eq!(stopped.report, some("result"));
        assert_eq!(stopped.stopped_ms, Some(900));

        let finished = named("f1", None, Some("fg job"), true);
        maps.read(&t1, &finished, 1_000);
        let already = subagent(&maps, "t1", "f1");
        assert!(!already.running);
        assert_eq!(already.stopped_ms, Some(1_000));

        let quick = named("g1", None, Some("quick job"), true);
        maps.read(&t1, &quick, 1_100);
        let late = ended("g1", Some("late report"));
        assert_eq!(maps.read(&t1, &late, 1_200), Change::Shaped);
        let kept = subagent(&maps, "t1", "g1");
        assert!(!kept.running);
        assert_eq!(kept.report, some("late report"));
    }

    #[test]
    fn a_session_ending_stops_its_subagents_and_a_closed_terminal_leaves_the_map() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        let t2 = terminal("t2");
        maps.seen(&t1, &[11], 0);
        maps.seen(&t2, &[22], 0);
        maps.read(&t1, &named("s1", None, Some("one"), false), 100);
        maps.read(&t2, &named("s2", None, Some("two"), false), 100);
        maps.read(&t1, &sent_to(22, "hello there", None), 200);
        maps.read(&t2, &received_from("code-a", 11, "hello there"), 300);
        let to_own_subagent = sent(peer(Some("s1"), None), "carry on");
        assert_eq!(maps.read(&t1, &to_own_subagent, 310), Change::None);
        let to_own_agent = sent_by(Some("s2"), peer(Some("main"), None), "done here");
        assert_eq!(maps.read(&t2, &to_own_agent, 320), Change::None);
        assert_eq!(maps.shown().talks.len(), 1);
        let to_a_peer_named_main = sent(peer(Some("main"), None), "over to you");
        assert_eq!(maps.read(&t2, &to_a_peer_named_main, 330), Change::Shaped);
        let main_peer = talk_of(&maps, "t2", MapPeer::Outside("main".to_string()));
        assert_eq!(main_peer.messages.len(), 1);
        maps.read(&t1, &called("c9", None, None, "stale call"), 4_000);

        assert_eq!(maps.session_ended(&t1, 5_000), Change::Shaped);
        assert!(!subagent(&maps, "t1", "s1").running);
        assert!(subagent(&maps, "t2", "s2").running);
        maps.read(&t1, &began("s9", None), 9_000);
        assert_eq!(subagent(&maps, "t1", "s9").description, None);

        assert_eq!(maps.terminal_closed(&t1), Change::Shaped);
        let shown = maps.shown();
        assert_eq!(shown.agents.len(), 1);
        assert_eq!(shown.agents[0].terminal, t2);
        let left: Vec<&MapPeer> = shown.talks.iter().map(|talk| &talk.peer).collect();
        assert_eq!(left, [&MapPeer::Outside("main".to_string())]);

        let to_old_label = sent(peer(Some("code-a"), None), "anyone there");
        maps.read(&t2, &to_old_label, 6_000);
        let outside = talk_of(&maps, "t2", MapPeer::Outside("code-a".to_string()));
        assert_eq!(outside.messages.len(), 1);

        let t3 = terminal("t3");
        maps.seen(&t3, &[33], 7_000);
        maps.read(&t3, &sent_to(33, "echo", None), 7_000);
        maps.read(&t3, &received_from("code-c", 33, "echo"), 7_100);
        let shown = maps.shown();
        let with_itself = MapPeer::Terminal(t3.clone());
        assert!(shown.talks.iter().all(|talk| talk.peer != with_itself));
    }

    #[test]
    fn a_message_joins_the_two_terminals_it_passed_between() {
        let a = terminal("t1");
        let b = terminal("t2");
        let e = terminal("t3");
        let with_b = MapPeer::Terminal(b.clone());
        let with_e = MapPeer::Terminal(e.clone());
        let outside_of = |label: &str| MapPeer::Outside(label.to_string());
        let known = || {
            let mut maps = AgentMaps::default();
            maps.seen(&a, &[11], 0);
            maps.seen(&b, &[22], 0);
            maps.seen(&e, &[33], 0);
            maps
        };

        let send = (a.clone(), sent_to(22, "hello", Some("Greet b")));
        let receipt = (b.clone(), received_from("code-a", 11, "hello"));
        for halves in [[send.clone(), receipt.clone()], [receipt, send]] {
            let mut maps = known();
            maps.read(&halves[0].0, &halves[0].1, 100);
            maps.read(&halves[1].0, &halves[1].1, 110);
            let shown = maps.shown();
            assert_eq!(shown.talks.len(), 1, "1: known terminals, either order");
            let talk = talk_of(&maps, "t1", with_b.clone());
            assert_eq!(talk.messages.len(), 1, "1: one entry for two halves");
            assert!(talk.messages[0].from_terminal);
            assert_eq!(talk.messages[0].summary, some("Greet b"));
        }

        let mut maps = known();
        maps.read(&b, &received_from("code-a", 11, "status please"), 100);
        maps.read(&a, &sent(peer(Some("code-1"), None), "status please"), 110);
        assert_eq!(maps.shown().talks.len(), 1, "2: no outside talk");
        let placed = talk_of(&maps, "t1", with_b.clone());
        assert_eq!(
            texts(&placed),
            ["status please"],
            "2: receipt, then by name"
        );

        let mut maps = known();
        maps.read(&a, &sent(peer(Some("code-b"), None), "ready?"), 100);
        let unplaced = talk_of(&maps, "t1", outside_of("code-b"));
        assert_eq!(texts(&unplaced), ["ready?"], "3: by name, waiting outside");
        maps.read(&b, &received_from("code-a", 11, "ready?"), 150);
        assert_eq!(maps.shown().talks.len(), 1, "3: the outside talk is gone");
        assert_eq!(texts(&talk_of(&maps, "t1", with_b.clone())), ["ready?"]);

        let mut maps = known();
        maps.read(&b, &received_from("code-a", 11, "same"), 100);
        maps.read(&e, &received_from("code-a", 11, "same"), 110);
        maps.read(&a, &sent_to(22, "same", None), 120);
        maps.read(&a, &sent_to(33, "same", None), 130);
        assert_eq!(maps.shown().talks.len(), 2, "4: one text to two terminals");
        assert_eq!(talk_of(&maps, "t1", with_b.clone()).messages.len(), 1);
        assert_eq!(talk_of(&maps, "t1", with_e.clone()).messages.len(), 1);

        let mut maps = known();
        maps.read(&b, &received_from("code-x", 99, "status?"), 100);
        maps.read(&e, &sent(peer(Some("code-y"), None), "status?"), 110);
        let outside_x = talk_of(&maps, "t2", outside_of("code-x"));
        assert_eq!(texts(&outside_x), ["status?"], "5: the receipt stays");
        let outside_y = talk_of(&maps, "t3", outside_of("code-y"));
        assert_eq!(texts(&outside_y), ["status?"], "5: the send is its own");

        let mut maps = known();
        maps.read(&a, &sent_to(900, "done", None), 100);
        maps.read(&b, &received_from("code-a", 11, "done"), 110);
        maps.read(&a, &sent_to(22, "done", None), 120);
        let with_outsider = talk_of(&maps, "t1", outside_of(&address(900)));
        assert_eq!(
            texts(&with_outsider),
            ["done"],
            "6: the outsider keeps its own"
        );
        assert_eq!(texts(&talk_of(&maps, "t1", with_b.clone())), ["done"]);

        let mut maps = known();
        maps.read(&a, &sent(peer(Some("code-b"), None), "hi"), 100);
        maps.read(&b, &sent_to(33, "yo", None), 110);
        maps.read(&e, &received_from("code-b", 22, "yo"), 120);
        assert_eq!(maps.shown().talks.len(), 2, "7: the name learned elsewhere");
        assert_eq!(texts(&talk_of(&maps, "t1", with_b.clone())), ["hi"]);

        let mut maps = known();
        maps.read(&a, &sent_to(900, "a", None), 100);
        maps.read(&a, &received_from("out-0", 900, "b"), 110);
        assert_eq!(maps.shown().talks.len(), 1, "8: one talk per outside agent");
        assert_eq!(
            texts(&talk_of(&maps, "t1", outside_of("out-0"))),
            ["a", "b"]
        );

        let words: Vec<String> = (0..100).map(|number| format!("w{number:02}")).collect();
        let plain = words.join(" ");
        let long = plain
            .replacen(' ', "\t", 1)
            .replacen("w02 w03", "w02  w03", 1);
        assert_eq!(long.chars().count(), 400);
        let received_text: String = plain.chars().take(250).collect();
        let cut: String = long.chars().take(300).collect();
        let expected = MapMessage {
            at_ms: 100,
            from_terminal: true,
            text: format!("{cut}{CUT_MARK}"),
            summary: some("Long"),
            terminal_tick: Some(1),
            peer_tick: Some(1),
        };
        let send = (a.clone(), sent_to(22, &long, Some("Long")));
        let receipt = (b.clone(), received_from("code-a", 11, &received_text));
        for halves in [[send.clone(), receipt.clone()], [receipt, send]] {
            let mut maps = known();
            maps.read(&halves[0].0, &halves[0].1, 100);
            maps.read(&halves[1].0, &halves[1].1, 150);
            let paired = talk_of(&maps, "t1", with_b.clone()).messages;
            assert_eq!(
                paired,
                std::slice::from_ref(&expected),
                "9: the send's text, the first time"
            );
        }

        let mut maps = AgentMaps::default();
        maps.seen(&b, &[22], 0);
        maps.read(&b, &received_from("code-a", 11, "early"), 100);
        let filed = talk_of(&maps, "t2", outside_of("code-a"));
        assert_eq!(texts(&filed), ["early"], "10: from a process not seen yet");
        assert_eq!(maps.seen(&a, &[11, 1], 105), Change::Shaped);
        maps.read(&a, &sent_to(22, "early", Some("Say early")), 110);
        assert_eq!(maps.shown().talks.len(), 1, "10: joined once seen");
        let joined = talk_of(&maps, "t1", with_b.clone());
        assert_eq!(joined.messages.len(), 1);
        assert_eq!(joined.messages[0].summary, some("Say early"));

        let mut maps = known();
        for at_ms in [100, 200] {
            maps.read(&a, &sent_to(22, "again", None), at_ms);
            maps.read(&b, &received_from("code-a", 11, "again"), at_ms + 10);
        }
        let twice = talk_of(&maps, "t1", with_b.clone());
        assert_eq!(texts(&twice), ["again", "again"], "11: the same text twice");

        let mut maps = known();
        for number in 0..51 {
            let note = sent_to(22, &format!("note {number}"), None);
            maps.read(&a, &note, 1_000 + number);
        }
        let capped = talk_of(&maps, "t1", with_b);
        assert_eq!(capped.messages.len(), 50, "12: the newest 50 are kept");
        assert_eq!(capped.messages[0].text, "note 1");
        assert_eq!(capped.messages[49].text, "note 50");

        let mut maps = known();
        maps.seen(&a, &[12], 10);
        maps.read(&b, &received_from("code-a", 11, "who?"), 20);
        let dropped = talk_of(&maps, "t2", outside_of("code-a"));
        assert_eq!(
            texts(&dropped),
            ["who?"],
            "13: a pid the latest post left out"
        );
        maps.read(&b, &received_from("code-z", 77, "late"), 30);
        assert_eq!(
            maps.seen(&e, &[77], 600_031),
            Change::None,
            "13: seen too late"
        );
        assert_eq!(texts(&talk_of(&maps, "t2", outside_of("code-z"))), ["late"]);
    }

    fn key_of(text: &str) -> String {
        let words: Vec<&str> = text.split_whitespace().collect();
        let collapsed = words.join(" ");
        collapsed.chars().take(200).collect()
    }

    fn index_of(terminal: &TerminalId) -> usize {
        let digits = &terminal.0[1..];
        digits.parse().expect("a terminal is t<n>")
    }

    #[test]
    fn shuffled_halves_always_give_one_entry_per_message() {
        const OUTSIDER: usize = 3;
        let pids = [100, 101, 102, 900];
        let names = ["code-0", "code-1", "code-2", "out-0"];
        let long = "word ".repeat(70);
        let pool = [
            "ok",
            "thanks",
            "see the diff",
            "see  the\ndiff",
            "done",
            &long,
        ];
        for seed in 0..300u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut roll = |bound: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % bound
            };
            let mut deliveries: Vec<(u64, usize, EntryRead)> = Vec::new();
            let mut truth = Vec::new();
            let mut sent_with_key: BTreeMap<(usize, String), (BTreeSet<usize>, bool)> =
                BTreeMap::new();
            let mut at_ms = 0;
            while truth.len() < 40 {
                let sender = roll(4) as usize;
                let receiver = roll(4) as usize;
                let text = pool[roll(6) as usize];
                let key = key_of(text);
                let to_name = roll(2) == 0 && sender != OUTSIDER;
                if sender == receiver {
                    continue;
                }
                let sent_before = sent_with_key.entry((sender, key.clone())).or_default();
                let named = to_name || sent_before.1;
                let elsewhere = sent_before.0.iter().any(|before| *before != receiver);
                if named && elsewhere {
                    continue;
                }
                sent_before.0.insert(receiver);
                if to_name {
                    sent_before.1 = true;
                }
                at_ms += roll(400);
                let gap = 1 + roll(3_000);
                let mut times = [at_ms, at_ms + gap];
                if roll(2) == 0 {
                    times.reverse();
                }
                if sender != OUTSIDER {
                    let mut to = peer(None, Some(&address(pids[receiver])));
                    let mut receiver_pid = Some(pids[receiver]);
                    if to_name {
                        to = peer(Some(names[receiver]), None);
                        receiver_pid = None;
                    }
                    let send = EntryRead::MessageOut {
                        to,
                        pid: receiver_pid,
                        text: text.to_string(),
                        summary: None,
                        context: StepContext::default(),
                    };
                    deliveries.push((times[0], sender, send));
                }
                if receiver != OUTSIDER {
                    let receipt = received_from(names[sender], pids[sender], text);
                    deliveries.push((times[1], receiver, receipt));
                }
                let low = sender.min(receiver);
                let high = sender.max(receiver);
                truth.push((low, high, sender, key));
            }
            deliveries.sort_by_key(|(at, _, _)| *at);

            let mut maps = AgentMaps::default();
            for (at, index, read) in &deliveries {
                let id = terminal(&format!("t{index}"));
                maps.seen(&id, &[pids[*index]], *at);
                maps.read(&id, read, *at);
            }
            let outsider_address = address(pids[OUTSIDER]);
            let mut found = Vec::new();
            for talk in maps.stored().talks {
                let own = index_of(&talk.terminal);
                let other = match &talk.peer {
                    MapPeer::Terminal(peer) => index_of(peer),
                    MapPeer::Outside(label) if label == names[OUTSIDER] => OUTSIDER,
                    MapPeer::Outside(label) if *label == outsider_address => OUTSIDER,
                    MapPeer::Outside(_) => usize::MAX,
                };
                for message in &talk.messages {
                    let mut from = other;
                    if message.from_terminal {
                        from = own;
                    }
                    let low = own.min(other);
                    let high = own.max(other);
                    found.push((low, high, from, key_of(&message.text)));
                }
            }
            truth.sort();
            found.sort();
            assert_eq!(found, truth, "seed {seed}");
        }
    }

    #[test]
    fn a_finished_subagent_leaves_the_shown_map_on_its_fourth_tick_but_stays_saved() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        maps.read(&t1, &named("s1", None, Some("job"), true), 0);

        prompt(&mut maps, "t1", 3);
        assert_eq!(shown_subagents(&maps), ["s1"]);

        prompt(&mut maps, "t1", 1);
        assert!(shown_subagents(&maps).is_empty());
        let saved = maps.saved_text().expect("the map can be written out");
        assert!(saved.contains("\"id\":\"s1\""));
    }

    #[test]
    fn one_submit_is_one_tick_and_a_batch_or_message_is_one_more() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");

        maps.read(&t1, &asked("turn-a"), 0);
        let stranger = peer(Some("stranger"), None);
        maps.read(&t1, &received(stranger, "hi"), 10);
        maps.read(&t1, &asked("turn-a"), 20);
        assert_eq!(ticks(&maps, "t1"), 2, "one prompt and one message");

        maps.read(&t1, &called("c1", None, None, "first"), 100);
        assert_eq!(ticks(&maps, "t1"), 3, "a batch opened");
        maps.read(&t1, &called("c2", None, None, "joined"), 200);
        assert_eq!(ticks(&maps, "t1"), 3, "a call joining the batch");
        maps.read(&t1, &called("c3", None, None, "second"), 5_000);
        assert_eq!(ticks(&maps, "t1"), 4, "a second batch");

        let to_main = sent_by(Some("s1"), peer(Some("main"), None), "report");
        maps.read(&t1, &to_main, 6_000);
        assert_eq!(ticks(&maps, "t1"), 4, "a message within one agent");
    }

    #[test]
    fn a_parent_stays_while_a_subagent_it_called_is_shown() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        maps.read(&t1, &named("g", None, Some("grandparent"), true), 0);
        maps.read(&t1, &called("c1", Some("g"), None, "parent"), 5_000);
        maps.read(&t1, &began("p", None), 5_100);
        maps.read(&t1, &called("c2", Some("p"), None, "child"), 10_000);
        maps.read(&t1, &began("c", None), 10_100);
        maps.read(&t1, &ended("p", None), 10_200);

        prompt(&mut maps, "t1", 6);
        assert_eq!(shown_subagents(&maps), ["g", "p", "c"]);

        maps.read(&t1, &ended("c", None), 6_000);
        prompt(&mut maps, "t1", 4);
        assert!(shown_subagents(&maps).is_empty());
    }

    #[test]
    fn a_talk_that_popped_out_comes_back_with_its_count() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        let out = peer(Some("out"), None);
        maps.read(&t1, &sent(out.clone(), "hi"), 0);
        assert_eq!(maps.shown().talks.len(), 1);

        prompt(&mut maps, "t1", 9);
        assert!(maps.shown().talks.is_empty());

        maps.read(&t1, &sent(out, "again"), 100);
        let back = maps.shown().talks;
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].messages.len(), 2);
    }

    #[test]
    fn an_unpaired_half_still_ages_its_talk_on_the_end_that_sent_it() {
        let mut sent_out = AgentMaps::default();
        let t1 = terminal("t1");
        sent_out.read(&t1, &sent_to(900, "x", None), 0);
        prompt(&mut sent_out, "t1", 8);
        assert_eq!(sent_out.shown().talks.len(), 1);
        prompt(&mut sent_out, "t1", 1);
        assert!(sent_out.shown().talks.is_empty());

        let mut heard = AgentMaps::default();
        heard.read(&t1, &received(peer(Some("stranger"), None), "ping"), 0);
        prompt(&mut heard, "t1", 9);
        assert!(heard.shown().talks.is_empty());
    }

    #[test]
    fn a_talk_moved_onto_a_terminal_keeps_each_tick_on_its_own_end() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        let t2 = terminal("t2");
        maps.seen(&t1, &[11], 0);
        maps.seen(&t2, &[22], 0);
        prompt(&mut maps, "t2", 2);

        maps.read(&t2, &sent(peer(Some("code-a"), None), "ready?"), 100);
        maps.read(&t1, &received_from("code-b", 22, "ready?"), 150);

        let talk = talk_of(&maps, "t1", MapPeer::Terminal(t2));
        assert_eq!(talk.messages[0].terminal_tick, Some(1), "t1's receipt");
        assert_eq!(talk.messages[0].peer_tick, Some(3), "t2's send");
    }

    #[test]
    fn a_terminal_with_only_faded_subagents_keeps_its_talks() {
        let mut maps = AgentMaps::default();
        let t1 = terminal("t1");
        maps.read(&t1, &named("s1", None, Some("job"), true), 0);
        maps.read(&t1, &sent(peer(Some("out"), None), "hi"), 10);

        prompt(&mut maps, "t1", 4);
        let shown = maps.shown();
        assert!(shown.agents.is_empty());
        assert_eq!(shown.talks.len(), 1);
    }

    #[test]
    fn a_saved_map_reads_back_and_what_was_running_is_stopped() {
        let mut built = AgentMaps::default();
        let t1 = terminal("t1");
        let t2 = terminal("t2");
        built.read(&t1, &named("s1", None, Some("running one"), false), 100);
        built.read(&t1, &named("s2", None, Some("stopped one"), true), 5_000);
        built.read(&t1, &stepped(Some("s2"), "ls"), 5_100);
        built.seen(&t1, &[11], 6_000);
        built.seen(&t2, &[22], 6_000);
        built.read(&t1, &sent_to(22, "hello", Some("Greet code-b")), 6_000);
        built.read(&t2, &received_from("code-a", 11, "hello"), 6_100);
        let stranger = peer(Some("stranger"), None);
        built.read(&t1, &received(stranger, "ping"), 6_200);
        assert_eq!(built.saved_text().as_deref(), Some(STORED_MAP));

        let mut restored = AgentMaps::from_saved(Some(STORED_MAP));
        let mut expected = built.shown();
        expected.agents[0].subagents[0].running = false;
        expected.agents[0].subagents[0].stopped_ms = Some(100);
        expected.agents[0].subagents[0].finished_tick = Some(4);
        assert_eq!(restored.shown(), expected);

        let restored_batches = expected.agents[0].subagents.iter().map(|s| s.batch);
        let newest_restored = restored_batches.max().expect("the terminal has subagents");
        restored.read(&t1, &called("c1", None, None, "fresh"), 10_000);
        restored.read(&t1, &began("s3", None), 10_100);
        assert!(subagent(&restored, "t1", "s3").batch > newest_restored);

        let older = STORED_MAP.replace("\"version\":3", "\"version\":2");
        let newer = STORED_MAP.replace("\"version\":3", "\"version\":4");
        let unknown_peer =
            STORED_MAP.replace(r#"{"Outside":"stranger"}"#, r#"{"Elsewhere":"stranger"}"#);
        for unreadable in [
            "not json",
            older.as_str(),
            newer.as_str(),
            unknown_peer.as_str(),
        ] {
            let empty = AgentMaps::from_saved(Some(unreadable));
            assert_eq!(empty.shown(), AgentMap::default());
        }
        assert_eq!(read_stored(&newer), Stored::Newer);
        assert_eq!(read_stored(&older), Stored::Unreadable);
        assert_eq!(read_stored(&unknown_peer), Stored::Unreadable);

        let mut crowded = AgentMaps::default();
        for number in 0..201 {
            let finished = named(&format!("s{number}"), None, Some("job"), true);
            crowded.read(&t1, &finished, number);
        }
        let shown = crowded.shown();
        let ids: Vec<&str> = shown.agents[0]
            .subagents
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids.len(), 200);
        assert_eq!(ids[0], "s1", "the oldest stopped one went first");

        let mut running = AgentMaps::default();
        for number in 0..201 {
            let launched = named(&format!("r{number}"), None, Some("job"), false);
            running.read(&t1, &launched, number);
        }
        let shown = running.shown();
        let kept = &shown.agents[0].subagents;
        assert_eq!(kept.len(), 200);
        assert_eq!(kept[0].id, "r1", "with none stopped, the oldest went");
    }
}
