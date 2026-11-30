use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;
use taco_agents::{EntryRead, StepContext};
use taco_protocol::{AgentMap, MapAgent, MapSubagent, RECENT_STEPS, Step, TerminalId};

use self::talks::Talks;

mod talks;

// Calls from one agent this close together are one batch.
const BATCH_WINDOW_MS: u64 = 2_000;
// A terminal keeps this many subagents, the oldest stopped ones going first.
const KEPT_SUBAGENTS: usize = 200;
// The version a map is saved under and read back by.
const MAP_VERSION: u32 = 1;
// The kind a call that names none stands for.
const DEFAULT_KIND: &str = "general-purpose";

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
}

#[derive(Serialize)]
struct Stored {
    version: u32,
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

fn stop(subagent: &mut MapSubagent, now_ms: u64) -> bool {
    if !subagent.running {
        return false;
    }
    subagent.running = false;
    subagent.stopped_ms = Some(now_ms);
    true
}

fn restored(mut subagents: Vec<MapSubagent>) -> TerminalAgents {
    // nothing will ever report the end of a subagent from an earlier launch
    for subagent in &mut subagents {
        let started = subagent.started_ms;
        stop(subagent, started);
    }
    let newest = subagents.iter().map(|subagent| subagent.batch).max();
    let mut batches = Batches::default();
    if let Some(newest) = newest {
        batches.next = newest + 1;
    }
    TerminalAgents {
        subagents,
        batches,
        ..TerminalAgents::default()
    }
}

fn read_stored(text: &str) -> Option<AgentMap> {
    let value: Value = serde_json::from_str(text).ok()?;
    let version_field = value.get("version")?;
    let version = version_field.as_u64()?;
    if version != u64::from(MAP_VERSION) {
        return None;
    }
    let map_field = value.get("map")?;
    let map = map_field.clone();
    serde_json::from_value(map).ok()
}

impl Batches {
    fn batch_for(&mut self, caller: &Option<String>, now_ms: u64) -> u32 {
        let joined = self.joined(caller, now_ms);
        let Some(batch) = joined else {
            let opened = self.next;
            self.next += 1;
            self.latest.insert(caller.clone(), (now_ms, opened));
            return opened;
        };
        self.latest.insert(caller.clone(), (now_ms, batch));
        batch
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

    fn called(&mut self, mut call: QueuedCall, now_ms: u64) -> Change {
        call.batch = self.batches.batch_for(&call.caller, now_ms);
        let kinds = self.waiting_kinds();
        let picked = pick_by_kind(&kinds, call.kind.as_deref());
        let Some(position) = picked else {
            self.calls.push(call);
            return Change::None;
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
            subagent.batch = self.batches.batch_for(&None, now_ms);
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
        let subagent = &mut self.subagents[index];
        if was_waiting && let Some(call) = queued {
            apply_call(subagent, call);
        }
        let finished = naming.finished;
        apply_naming_texts(subagent, naming);
        if finished {
            stop(subagent, now_ms);
        }
        let moved = *subagent != before;
        shaped_if(moved)
    }

    fn add_named(&mut self, agent: &str, queued: Option<QueuedCall>, naming: Naming, now_ms: u64) {
        let mut subagent = new_subagent(agent, None, now_ms);
        if let Some(call) = queued {
            apply_call(&mut subagent, call);
        } else {
            subagent.batch = self.batches.batch_for(&None, now_ms);
        }
        let finished = naming.finished;
        apply_naming_texts(&mut subagent, naming);
        if finished {
            stop(&mut subagent, now_ms);
        }
        self.add(subagent);
    }

    fn ended(&mut self, agent: &str, report: Option<String>, now_ms: u64) -> Change {
        let Some(index) = self.index_of(agent) else {
            return Change::None;
        };
        self.stop_waiting(agent);
        let subagent = &mut self.subagents[index];
        let mut moved = stop(subagent, now_ms);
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
        let subagent = &mut self.subagents[index];
        let mut moved = false;
        if subagent.report.is_none() {
            subagent.report = Some(text.to_string());
            moved = true;
        }
        if stop(subagent, now_ms) {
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
        for subagent in &mut self.subagents {
            if stop(subagent, now_ms) {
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
        let Some(map) = read_stored(text) else {
            return AgentMaps::default();
        };
        let mut terminals = BTreeMap::new();
        for agent in map.agents {
            terminals.insert(agent.terminal, restored(agent.subagents));
        }
        AgentMaps {
            terminals,
            talks: Talks::from_saved(map.talks),
        }
    }

    /// Folds one read of a hook's payload from a terminal into the map.
    pub(crate) fn read(&mut self, terminal: &TerminalId, read: &EntryRead, now_ms: u64) -> Change {
        match read {
            EntryRead::MessageIn { from, text, .. } => {
                self.talks.message_in(terminal, from, text, now_ms)
            }
            EntryRead::MessageOut { to, text, .. } => {
                self.talks.message_out(terminal, to, text, now_ms)
            }
            _ => self.read_subagents(terminal, read, now_ms),
        }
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
        let had_subagents = removed.is_some_and(|agents| !agents.subagents.is_empty());
        let had_talks = self.talks.forget(terminal);
        let moved = had_subagents || had_talks;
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

    /// The map as the window draws it: only terminals that have subagents.
    pub(crate) fn shown(&self) -> AgentMap {
        let mut agents = Vec::new();
        for (terminal, held) in &self.terminals {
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
            talks: self.talks.shown(),
        }
    }

    /// The map as it is stored, `{"version":1,"map":...}`; none when it cannot be written out.
    pub(crate) fn saved_text(&self) -> Option<String> {
        let stored = Stored {
            version: MAP_VERSION,
            map: self.shown(),
        };
        serde_json::to_string(&stored).ok()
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
    use taco_agents::{CUT_MARK, EntryRead, StepContext};
    use taco_protocol::{
        AgentMap, MapMessage, MapPeer, MapSubagent, MapTalk, Peer, Step, TerminalId,
    };

    use super::{AgentMaps, Change};

    const STORED_MAP: &str = r#"{"version":1,"map":{"agents":[{"terminal":"t1","subagents":[{"id":"s1","parent":null,"description":"running one","brief":null,"kind":null,"batch":0,"running":true,"steps":0,"recent_steps":[],"report":null,"started_ms":100,"stopped_ms":null},{"id":"s2","parent":null,"description":"stopped one","brief":null,"kind":null,"batch":1,"running":false,"steps":1,"recent_steps":[{"Did":{"tool":"Bash","summary":"ls","failed":null}}],"report":null,"started_ms":5000,"stopped_ms":5000}]}],"talks":[{"terminal":"t1","peer":{"Terminal":"t2"},"messages":[{"at_ms":6000,"from_terminal":true,"text":"hello"}]},{"terminal":"t1","peer":{"Outside":"stranger"},"messages":[{"at_ms":6200,"from_terminal":false,"text":"ping"}]}]}}"#;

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

    fn sent(to: Peer, text: &str) -> EntryRead {
        let context = StepContext::default();
        EntryRead::MessageOut {
            to,
            text: text.to_string(),
            context,
        }
    }

    fn received(from: Peer, text: &str) -> EntryRead {
        EntryRead::MessageIn {
            from,
            text: text.to_string(),
            turn: None,
        }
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
        assert_eq!(maps.read(&t1, &call, 0), Change::None);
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
        maps.read(&t1, &named("s1", None, Some("one"), false), 100);
        maps.read(&t2, &named("s2", None, Some("two"), false), 100);
        let to_b = sent(peer(Some("code-b"), None), "hello there");
        maps.read(&t1, &to_b, 200);
        let from_a = peer(Some("code-a"), Some("uds:/x.sock"));
        maps.read(&t2, &received(from_a, "hello there"), 300);
        assert_eq!(maps.shown().talks.len(), 1);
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
        assert!(shown.talks.is_empty());

        let to_old_label = sent(peer(Some("code-a"), None), "anyone there");
        maps.read(&t2, &to_old_label, 6_000);
        let outside = talk_of(&maps, "t2", MapPeer::Outside("code-a".to_string()));
        assert_eq!(outside.messages.len(), 1);

        let t3 = terminal("t3");
        let to_itself = peer(Some("code-c"), None);
        maps.read(&t3, &sent(to_itself, "echo"), 7_000);
        let from_itself = peer(Some("code-c"), Some("uds:/c.sock"));
        maps.read(&t3, &received(from_itself, "echo"), 7_100);
        let shown = maps.shown();
        let with_itself = MapPeer::Terminal(t3.clone());
        assert!(shown.talks.iter().all(|talk| talk.peer != with_itself));
    }

    #[test]
    fn a_message_joins_the_two_terminals_it_passed_between() {
        let mut maps = AgentMaps::default();
        let sender = terminal("t2");
        let receiver = terminal("t1");

        let words: Vec<String> = (0..100).map(|number| format!("w{number:02}")).collect();
        let plain = words.join(" ");
        let long = plain
            .replacen(' ', "\t", 1)
            .replacen("w02 w03", "w02  w03", 1);
        assert_eq!(long.chars().count(), 400);
        let received_text: String = plain.chars().take(250).collect();
        let to_b = peer(Some("code-b"), None);
        maps.read(&sender, &sent(to_b.clone(), &long), 100);
        let outside_before = talk_of(&maps, "t2", MapPeer::Outside("code-b".to_string()));
        assert_eq!(outside_before.messages.len(), 1);

        let from_a = peer(Some("code-a"), Some("uds:/x.sock"));
        maps.read(&receiver, &received(from_a, &received_text), 150);
        let shown = maps.shown();
        assert_eq!(shown.talks.len(), 1, "the outside talk merged away");
        let cut: String = long.chars().take(300).collect();
        let expected = MapMessage {
            at_ms: 100,
            from_terminal: false,
            text: format!("{cut}{CUT_MARK}"),
        };
        let joined = talk_of(&maps, "t1", MapPeer::Terminal(sender.clone()));
        assert_eq!(joined.messages, vec![expected]);

        let later_from_a = peer(None, Some("uds:/x.sock"));
        maps.read(&receiver, &received(later_from_a.clone(), "second"), 200);
        let joined = talk_of(&maps, "t1", MapPeer::Terminal(sender.clone()));
        assert_eq!(joined.messages.len(), 2);
        assert!(!joined.messages[1].from_terminal);

        maps.read(&sender, &sent(to_b.clone(), "third"), 300);
        let placed = talk_of(&maps, "t1", MapPeer::Terminal(sender.clone()));
        assert_eq!(placed.messages.len(), 3, "placed at once");
        maps.read(&receiver, &received(later_from_a, "third"), 310);
        let once = talk_of(&maps, "t1", MapPeer::Terminal(sender.clone()));
        assert_eq!(once.messages.len(), 3, "its receipt adds no second copy");

        let stranger = peer(Some("stranger"), Some("uds:/y.sock"));
        maps.read(&receiver, &received(stranger, "who is this"), 400);
        let by_name = talk_of(&maps, "t1", MapPeer::Outside("stranger".to_string()));
        assert_eq!(by_name.messages.len(), 1);
        let unnamed = peer(None, Some("uds:/z.sock"));
        maps.read(&receiver, &received(unnamed, "psst"), 410);
        let by_address = talk_of(&maps, "t1", MapPeer::Outside("uds:/z.sock".to_string()));
        assert_eq!(by_address.messages.len(), 1);

        for number in 0..51 {
            let note = sent(to_b.clone(), &format!("note {number}"));
            maps.read(&sender, &note, 1_000 + number);
        }
        let capped = talk_of(&maps, "t1", MapPeer::Terminal(sender));
        assert_eq!(capped.messages.len(), 50);
        assert_eq!(capped.messages[0].text, "note 1");
        assert_eq!(capped.messages[49].text, "note 50");

        let mut ordering = AgentMaps::default();
        let early_sender = terminal("t5");
        let early_receiver = terminal("t6");
        let to_q = peer(Some("code-q"), None);
        ordering.read(&early_sender, &sent(to_q.clone(), "hello"), 100);
        let from_p = peer(Some("code-p"), Some("uds:/p.sock"));
        ordering.read(&early_receiver, &received(from_p, "hello"), 150);
        let to_r = peer(Some("code-r"), None);
        ordering.read(&early_sender, &sent(to_r, "early"), 200);
        ordering.read(&early_sender, &sent(to_q, "later"), 300);
        let from_s = peer(Some("code-s"), Some("uds:/s.sock"));
        ordering.read(&early_receiver, &received(from_s, "early"), 400);
        let merged = talk_of(&ordering, "t5", MapPeer::Terminal(early_receiver));
        let texts: Vec<&str> = merged.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["hello", "early", "later"]);

        let mut outside = AgentMaps::default();
        let watcher = terminal("t1");
        let known_as = peer(Some("code-x"), Some("uds:/o.sock"));
        outside.read(&watcher, &received(known_as, "hi"), 100);
        let by_address = peer(None, Some("uds:/o.sock"));
        outside.read(&watcher, &sent(by_address, "to the address"), 200);
        let by_name = peer(Some("code-x"), None);
        outside.read(&watcher, &sent(by_name, "to the name"), 300);
        assert_eq!(outside.shown().talks.len(), 1);
        let one_peer = talk_of(&outside, "t1", MapPeer::Outside("code-x".to_string()));
        assert_eq!(one_peer.messages.len(), 3);
    }

    #[test]
    fn a_saved_map_reads_back_and_what_was_running_is_stopped() {
        let mut built = AgentMaps::default();
        let t1 = terminal("t1");
        let t2 = terminal("t2");
        built.read(&t1, &named("s1", None, Some("running one"), false), 100);
        built.read(&t1, &named("s2", None, Some("stopped one"), true), 5_000);
        built.read(&t1, &stepped(Some("s2"), "ls"), 5_100);
        built.read(&t1, &sent(peer(Some("code-b"), None), "hello"), 6_000);
        let from_a = peer(Some("code-a"), Some("uds:/x.sock"));
        built.read(&t2, &received(from_a, "hello"), 6_100);
        let stranger = peer(Some("stranger"), None);
        built.read(&t1, &received(stranger, "ping"), 6_200);
        assert_eq!(built.saved_text().as_deref(), Some(STORED_MAP));

        let mut restored = AgentMaps::from_saved(Some(STORED_MAP));
        let mut expected = built.shown();
        expected.agents[0].subagents[0].running = false;
        expected.agents[0].subagents[0].stopped_ms = Some(100);
        assert_eq!(restored.shown(), expected);

        let restored_batches = expected.agents[0].subagents.iter().map(|s| s.batch);
        let newest_restored = restored_batches.max().expect("the terminal has subagents");
        restored.read(&t1, &called("c1", None, None, "fresh"), 10_000);
        restored.read(&t1, &began("s3", None), 10_100);
        assert!(subagent(&restored, "t1", "s3").batch > newest_restored);

        let newer = STORED_MAP.replace("\"version\":1", "\"version\":2");
        for unreadable in ["not json", newer.as_str()] {
            let empty = AgentMaps::from_saved(Some(unreadable));
            assert_eq!(empty.shown(), AgentMap::default());
        }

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
