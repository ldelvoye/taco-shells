use std::collections::{BTreeMap, HashMap};

use taco_protocol::{
    AgentMap, MapAgent, MapMessage, MapPeer, MapSubagent, MapTalk, RowState, TabGroupId, TerminalId,
};

use super::geometry::{ARC_GAP, Point, arc_angles, arc_of, arc_point};
use super::groups::{GROUP_LABEL_GAP, GROUP_LABEL_HEIGHT, GROUP_PADDING, SceneGroup, groups_in};
use super::layout::{
    Fan, Hub, LINE_CLEARANCE, Layout, Line, NEW_BODY_DISTANCE, SPOKE_GAP, Spring, Ties, Wanted,
};

pub(crate) const BOX_MIN_WIDTH: f32 = 72.0;
pub(crate) const BOX_MAX_WIDTH: f32 = 320.0;
pub(crate) const BOX_HEIGHT: f32 = 30.0;
// A box's state mark and the padding around its name.
const BOX_FRAME_WIDTH: f32 = 36.0;
// A rough advance per glyph at the box's text size; a box's real width is its content's.
const BOX_GLYPH_ADVANCE: f32 = 6.6;
// Clearance added to half a box's width for its body in the layout.
const BOX_ROOM_MARGIN: f32 = 12.0;
// The half width of box the arcs were tuned for; a wider box pushes its arcs out by the excess.
const ARC_BOX_HALF_WIDTH: f32 = 84.0;
pub(crate) const DOT_SIZE: f32 = 20.0;
const HUB_ROOM: f32 = 90.0;
const HUB_CHARGE: f32 = -1500.0;
const BATCH_ROOM_BASE: f32 = 14.0;
const BATCH_ROOM_PER_SUBAGENT: f32 = 9.0;
const BATCH_CHARGE: f32 = -380.0;
const BATCH_SPRING_BASE: f32 = 92.0;
const BATCH_SPRING_PER_SUBAGENT: f32 = 5.0;
const BATCH_SPRING_STRENGTH: f32 = 0.9;
const NESTED_EXTRA: f32 = 60.0;
const OUTSIDE_ROOM: f32 = 50.0;
const OUTSIDE_CHARGE: f32 = -900.0;
const TALK_LENGTH: f32 = 280.0;
// The share of a ring its arcs and dashed lines may fill before it grows.
const RING_FILL: f32 = 0.8;
// The length a dashed line keeps beyond its two agents' rings.
const TALK_ROOM: f32 = 110.0;
// Weak, so two agents that talked drift together without dragging their arcs along.
const TALK_STRENGTH: f32 = 0.35;
const GROUP_GAP: f32 = 60.0;
const GROUP_STRENGTH: f32 = 0.35;
const MIN_ARC_RADIUS: f32 = 88.0;
pub(crate) const UNNAMED_SUBAGENT: &str = "subagent";
const DIGEST_WORDS: usize = 6;
pub(crate) const CUT_MARK: &str = "…";

type BatchId = (Option<String>, u32);

/// What one simulated body stands for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BodyKey {
    Agent(TerminalId),
    Outside(String),
    Batch {
        terminal: TerminalId,
        parent: Option<String>,
        batch: u32,
    },
}

/// The tab group a box's terminal is in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BoxGroup {
    pub(crate) id: TabGroupId,
    pub(crate) name: String,
    /// The tab group's place among the arrangement's tab groups, which picks its colour.
    pub(crate) place: usize,
}

/// A terminal that holds an agent, as the terminal list names it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgentBox {
    pub(crate) terminal: TerminalId,
    pub(crate) name: String,
    pub(crate) state: RowState,
    pub(crate) group: Option<BoxGroup>,
}

/// What a drawn box stands for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BoxKey {
    Agent(TerminalId),
    Outside(String),
}

/// An agent or an outside agent, at its place in the world.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneBox {
    pub(crate) key: BoxKey,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) name: String,
    pub(crate) state: Option<RowState>,
    /// The box's drawn width as estimated from its name.
    pub(crate) width: f32,
    pub(crate) group: Option<String>,
}

/// A subagent, at its place on its batch's arc.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneDot {
    pub(crate) terminal: TerminalId,
    pub(crate) id: String,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) running: bool,
    pub(crate) label: String,
    pub(crate) label_on_left: bool,
}

/// What a line on the map joins.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Link {
    /// A subagent to its caller: `from` is the caller's end, `to` the subagent's.
    Subagent {
        terminal: TerminalId,
        id: String,
        /// The subagent that called it; none when its agent did.
        parent: Option<String>,
    },
    /// The talk at this place in the map's talks: `from` is the talk's own terminal, `to` its peer.
    Talk(usize),
}

/// A line between two world points; dashed for a talk.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneLine {
    pub(crate) from: Point,
    pub(crate) to: Point,
    pub(crate) dashed: bool,
    pub(crate) link: Link,
}

/// The message count of a talk, at the middle of its line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneBadge {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) count: usize,
    /// What the talk's newest message is about, in a few words.
    pub(crate) digest: String,
    /// The talk's index in the map.
    pub(crate) talk: usize,
}

/// Everything the map draws, in world coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Scene {
    pub(crate) boxes: Vec<SceneBox>,
    pub(crate) dots: Vec<SceneDot>,
    pub(crate) lines: Vec<SceneLine>,
    pub(crate) badges: Vec<SceneBadge>,
    pub(crate) groups: Vec<SceneGroup>,
}

/// What the layout simulates for a map: its bodies, the springs between them, and the shapes and lines its rules read.
pub(crate) struct Bodies {
    pub(crate) wanted: Vec<Wanted<BodyKey>>,
    pub(crate) springs: Vec<Spring<BodyKey>>,
    pub(crate) ties: Ties<BodyKey>,
}

impl From<BoxKey> for BodyKey {
    fn from(key: BoxKey) -> Self {
        match key {
            BoxKey::Agent(terminal) => BodyKey::Agent(terminal),
            BoxKey::Outside(label) => BodyKey::Outside(label),
        }
    }
}

/// The bodies, springs and ties the layout needs for this map and these boxes.
pub(crate) fn bodies_for(map: &AgentMap, boxes: &[AgentBox]) -> Bodies {
    let mut wanted = Vec::new();
    let mut springs = Vec::new();
    let mut hubs = Vec::new();
    let mut lines = Vec::new();
    let members = members_by_group(boxes);

    for one in boxes {
        wanted.push(Wanted {
            key: BodyKey::Agent(one.terminal.clone()),
            radius: box_room(&one.name, HUB_ROOM),
            charge: HUB_CHARGE,
            near: None,
            start: NEW_BODY_DISTANCE,
        });
        let hub = hub_for(one, map, boxes, &members, hubs.len());
        hubs.push(hub);
    }
    for agent in &map.agents {
        if is_boxed(boxes, &agent.terminal) {
            let ring = ring_of_agent(map, boxes, &agent.terminal);
            add_batches(agent, ring, &mut wanted, &mut springs);
        }
    }
    add_talks(
        map,
        boxes,
        &mut wanted,
        &mut springs,
        &mut hubs,
        &mut lines,
        members.len(),
    );

    add_group_springs(&members, &mut springs);
    Bodies {
        wanted,
        springs,
        ties: Ties { hubs, lines },
    }
}

/// A box's drawn width, estimated from its name.
pub(crate) fn box_width(name: &str) -> f32 {
    let characters = name.chars().count() as f32;
    let estimate = BOX_FRAME_WIDTH + BOX_GLYPH_ADVANCE * characters;
    estimate.clamp(BOX_MIN_WIDTH, BOX_MAX_WIDTH)
}

/// A message in a few words: its summary, else its first words.
pub(crate) fn digest_of(message: &MapMessage) -> String {
    if let Some(summary) = &message.summary {
        return summary.clone();
    }
    let words: Vec<&str> = message.text.split_whitespace().collect();
    if words.len() <= DIGEST_WORDS {
        return words.join(" ");
    }
    let opening = words[..DIGEST_WORDS].join(" ");
    format!("{opening}{CUT_MARK}")
}

/// The scene the layout's positions give the map.
pub(crate) fn scene_of(map: &AgentMap, boxes: &[AgentBox], layout: &Layout<BodyKey>) -> Scene {
    let scene_boxes = boxes_in(boxes, layout);
    let dots = dots_in(map, boxes, layout);
    let mut lines = solid_lines(map, &dots, layout);
    let (talk_lines, badges) = talk_links(map, layout, &scene_boxes);
    lines.extend(talk_lines);
    let members = members_by_group(boxes);
    let groups = groups_in(&scene_boxes, &dots, &members);
    Scene {
        boxes: scene_boxes,
        dots,
        lines,
        badges,
        groups,
    }
}

/// A talk's own agent, then its peer.
pub(crate) fn talk_ends(talk: &MapTalk) -> (BoxKey, BoxKey) {
    let own = BoxKey::Agent(talk.terminal.clone());
    let peer = match &talk.peer {
        MapPeer::Terminal(other) => BoxKey::Agent(other.clone()),
        MapPeer::Outside(label) => BoxKey::Outside(label.clone()),
    };
    (own, peer)
}

fn is_boxed(boxes: &[AgentBox], terminal: &TerminalId) -> bool {
    boxes.iter().any(|one| one.terminal == *terminal)
}

fn box_room(name: &str, least: f32) -> f32 {
    let half = box_width(name) / 2.0;
    let room = half + BOX_ROOM_MARGIN;
    room.max(least)
}

fn extra_reach(boxes: &[AgentBox], terminal: &TerminalId) -> Option<f32> {
    let one = boxes.iter().find(|one| one.terminal == *terminal)?;
    let half = box_width(&one.name) / 2.0;
    let beyond = half - ARC_BOX_HALF_WIDTH;
    Some(beyond.max(0.0))
}

fn batches_of(agent: &MapAgent) -> BTreeMap<BatchId, Vec<&MapSubagent>> {
    let mut batches: BTreeMap<BatchId, Vec<&MapSubagent>> = BTreeMap::new();
    for subagent in &agent.subagents {
        let id = (subagent.parent.clone(), subagent.batch);
        batches.entry(id).or_default().push(subagent);
    }
    batches
}

fn batch_key(terminal: &TerminalId, id: &BatchId) -> BodyKey {
    BodyKey::Batch {
        terminal: terminal.clone(),
        parent: id.0.clone(),
        batch: id.1,
    }
}

fn hub_for(
    one: &AgentBox,
    map: &AgentMap,
    boxes: &[AgentBox],
    members: &[Vec<&AgentBox>],
    placed: usize,
) -> Hub<BodyKey> {
    let mut fans = Vec::new();
    let mut least_arc = MIN_ARC_RADIUS;
    let own = map
        .agents
        .iter()
        .find(|agent| agent.terminal == one.terminal);
    if let Some(agent) = own
        && let Some(reach) = extra_reach(boxes, &agent.terminal)
    {
        least_arc += reach;
        for (id, subagents) in batches_of(agent) {
            fans.push(Fan {
                key: batch_key(&agent.terminal, &id),
                count: subagents.len(),
            });
        }
    }

    let mut region = region_of_its_own(members.len(), placed);
    let mut padding = 0.0;
    let mut name_room = 0.0;
    if one.group.is_some() {
        let position = members
            .iter()
            .position(|group| group.iter().any(|member| member.terminal == one.terminal));
        if let Some(index) = position {
            region = index;
            padding = GROUP_PADDING;
            name_room = GROUP_LABEL_GAP + GROUP_LABEL_HEIGHT;
        }
    }
    Hub {
        key: BodyKey::Agent(one.terminal.clone()),
        half_width: box_width(&one.name) / 2.0,
        half_height: BOX_HEIGHT / 2.0,
        least_arc,
        fans,
        region,
        padding,
        name_room,
    }
}

// The distance from an agent at which all its top-level batches rest: room for the largest, or for the whole crowd if that needs more.
fn ring_of(agent: &MapAgent, reach: f32, lines: usize) -> f32 {
    let mut largest = 0;
    // The length along the ring that its arcs and dashed lines take up.
    let mut taken = 0.0;
    let mut has_batches = false;
    for (id, members) in batches_of(agent) {
        has_batches = true;
        // A nested batch rests outside the ring, so it takes no room on it.
        if id.0.is_some() {
            continue;
        }
        largest = largest.max(members.len());
        let gaps = members.len() as f32 - 1.0;
        taken += gaps * ARC_GAP + SPOKE_GAP;
    }
    if !has_batches {
        return 0.0;
    }
    taken += 2.0 * LINE_CLEARANCE * lines as f32;

    let floor = BATCH_SPRING_BASE + BATCH_SPRING_PER_SUBAGENT * largest as f32;
    let crowd = taken / (std::f32::consts::TAU * RING_FILL);
    floor.max(crowd) + reach
}

// A talk's two ends when both are on the map, which is when it is drawn as a dashed line.
fn drawn_ends(talk: &MapTalk, boxes: &[AgentBox]) -> Option<(BoxKey, BoxKey)> {
    if !is_boxed(boxes, &talk.terminal) {
        return None;
    }
    let (own, peer) = talk_ends(talk);
    if let BoxKey::Agent(other) = &peer
        && !is_boxed(boxes, other)
    {
        return None;
    }
    Some((own, peer))
}

fn dashed_lines_of(map: &AgentMap, boxes: &[AgentBox], terminal: &TerminalId) -> usize {
    let agent = BoxKey::Agent(terminal.clone());
    let mut count = 0;
    for talk in &map.talks {
        let Some((own, peer)) = drawn_ends(talk, boxes) else {
            continue;
        };
        if own == agent || peer == agent {
            count += 1;
        }
    }
    count
}

// The number of a region that holds one hub: past the tab groups' numbers, and unique because each hub placed raises it.
fn region_of_its_own(group_count: usize, hubs_placed: usize) -> usize {
    group_count + hubs_placed
}

fn ring_of_agent(map: &AgentMap, boxes: &[AgentBox], terminal: &TerminalId) -> f32 {
    let Some(agent) = map.agents.iter().find(|agent| agent.terminal == *terminal) else {
        return 0.0;
    };
    let Some(reach) = extra_reach(boxes, terminal) else {
        return 0.0;
    };
    let lines = dashed_lines_of(map, boxes, terminal);
    ring_of(agent, reach, lines)
}

fn ring_of_end(map: &AgentMap, boxes: &[AgentBox], end: &BoxKey) -> f32 {
    match end {
        BoxKey::Agent(terminal) => ring_of_agent(map, boxes, terminal),
        BoxKey::Outside(_) => 0.0,
    }
}

fn add_batches(
    agent: &MapAgent,
    ring: f32,
    wanted: &mut Vec<Wanted<BodyKey>>,
    springs: &mut Vec<Spring<BodyKey>>,
) {
    let hub = BodyKey::Agent(agent.terminal.clone());
    for (id, members) in batches_of(agent) {
        let count = members.len() as f32;
        let key = batch_key(&agent.terminal, &id);
        let mut length = ring;
        if id.0.is_some() {
            length += NESTED_EXTRA;
        }
        wanted.push(Wanted {
            key: key.clone(),
            radius: BATCH_ROOM_BASE + BATCH_ROOM_PER_SUBAGENT * count,
            charge: BATCH_CHARGE,
            near: Some(hub.clone()),
            start: length,
        });
        springs.push(Spring {
            from: hub.clone(),
            to: key,
            length,
            strength: BATCH_SPRING_STRENGTH,
        });
    }
}

fn add_talks(
    map: &AgentMap,
    boxes: &[AgentBox],
    wanted: &mut Vec<Wanted<BodyKey>>,
    springs: &mut Vec<Spring<BodyKey>>,
    hubs: &mut Vec<Hub<BodyKey>>,
    lines: &mut Vec<Line<BodyKey>>,
    group_count: usize,
) {
    for talk in &map.talks {
        let Some((own, peer_box)) = drawn_ends(talk, boxes) else {
            continue;
        };
        let own_ring = ring_of_end(map, boxes, &own);
        let peer_ring = ring_of_end(map, boxes, &peer_box);
        let hub = BodyKey::from(own);
        let peer = BodyKey::from(peer_box);
        if let BodyKey::Outside(label) = &peer
            && !wanted.iter().any(|one| one.key == peer)
        {
            wanted.push(Wanted {
                key: peer.clone(),
                radius: box_room(label, OUTSIDE_ROOM),
                charge: OUTSIDE_CHARGE,
                near: Some(hub.clone()),
                start: NEW_BODY_DISTANCE,
            });
            let own_region = region_of_its_own(group_count, hubs.len());
            hubs.push(Hub {
                key: peer.clone(),
                half_width: box_width(label) / 2.0,
                half_height: BOX_HEIGHT / 2.0,
                least_arc: MIN_ARC_RADIUS,
                fans: Vec::new(),
                region: own_region,
                padding: 0.0,
                name_room: 0.0,
            });
        }
        lines.push((hub.clone(), peer.clone()));
        let length = TALK_LENGTH.max(own_ring + peer_ring + TALK_ROOM);
        springs.push(Spring {
            from: hub,
            to: peer,
            length,
            strength: TALK_STRENGTH,
        });
    }
}

pub(crate) fn members_by_group(boxes: &[AgentBox]) -> Vec<Vec<&AgentBox>> {
    let mut ids: Vec<&TabGroupId> = Vec::new();
    let mut members: Vec<Vec<&AgentBox>> = Vec::new();
    for one in boxes {
        let Some(group) = &one.group else {
            continue;
        };
        let known = ids.iter().position(|id| **id == group.id);
        match known {
            Some(index) => members[index].push(one),
            None => {
                ids.push(&group.id);
                members.push(vec![one]);
            }
        }
    }
    members
}

fn add_group_springs(members: &[Vec<&AgentBox>], springs: &mut Vec<Spring<BodyKey>>) {
    for group in members {
        for (index, first) in group.iter().enumerate() {
            for second in &group[index + 1..] {
                let halves = box_width(&first.name) / 2.0 + box_width(&second.name) / 2.0;
                springs.push(Spring {
                    from: BodyKey::Agent(first.terminal.clone()),
                    to: BodyKey::Agent(second.terminal.clone()),
                    length: GROUP_GAP + halves,
                    strength: GROUP_STRENGTH,
                });
            }
        }
    }
}

fn boxes_in(boxes: &[AgentBox], layout: &Layout<BodyKey>) -> Vec<SceneBox> {
    let mut found = Vec::new();
    for (key, body) in layout.bodies() {
        match key {
            BodyKey::Agent(terminal) => {
                let Some(one) = boxes.iter().find(|one| one.terminal == *terminal) else {
                    continue;
                };
                let group = one.group.as_ref().map(|own| own.name.clone());
                found.push(SceneBox {
                    key: BoxKey::Agent(terminal.clone()),
                    x: body.x,
                    y: body.y,
                    name: one.name.clone(),
                    state: Some(one.state),
                    width: box_width(&one.name),
                    group,
                });
            }
            BodyKey::Outside(label) => found.push(SceneBox {
                key: BoxKey::Outside(label.clone()),
                x: body.x,
                y: body.y,
                name: label.clone(),
                state: None,
                width: box_width(label),
                group: None,
            }),
            BodyKey::Batch { .. } => {}
        }
    }
    found
}

fn dots_in(map: &AgentMap, boxes: &[AgentBox], layout: &Layout<BodyKey>) -> Vec<SceneDot> {
    let mut dots = Vec::new();
    for agent in &map.agents {
        let Some(hub) = layout.position(&BodyKey::Agent(agent.terminal.clone())) else {
            continue;
        };
        let Some(extra) = extra_reach(boxes, &agent.terminal) else {
            continue;
        };
        let least = MIN_ARC_RADIUS + extra;
        for (id, members) in batches_of(agent) {
            let Some(anchor) = layout.position(&batch_key(&agent.terminal, &id)) else {
                continue;
            };
            dots.extend(arc_dots(&agent.terminal, &members, hub, anchor, least));
        }
    }
    dots
}

fn arc_dots(
    terminal: &TerminalId,
    members: &[&MapSubagent],
    hub: Point,
    anchor: Point,
    least: f32,
) -> Vec<SceneDot> {
    let arc = arc_of(hub, anchor, least);
    let angles = arc_angles(&arc, members.len());

    let mut dots = Vec::new();
    for (member, angle) in members.iter().zip(angles) {
        let place = arc_point(hub, &arc, angle);
        let label = match &member.description {
            Some(description) => description.clone(),
            None => UNNAMED_SUBAGENT.to_string(),
        };
        dots.push(SceneDot {
            terminal: terminal.clone(),
            id: member.id.clone(),
            x: place.0,
            y: place.1,
            running: member.running,
            label,
            label_on_left: angle.cos() < 0.0,
        });
    }
    dots
}

fn solid_lines(map: &AgentMap, dots: &[SceneDot], layout: &Layout<BodyKey>) -> Vec<SceneLine> {
    let mut places: HashMap<(&TerminalId, &str), Point> = HashMap::new();
    for dot in dots {
        places.insert((&dot.terminal, dot.id.as_str()), (dot.x, dot.y));
    }

    let mut lines = Vec::new();
    for agent in &map.agents {
        let Some(hub) = layout.position(&BodyKey::Agent(agent.terminal.clone())) else {
            continue;
        };
        for subagent in &agent.subagents {
            let Some(to) = places.get(&(&agent.terminal, subagent.id.as_str())) else {
                continue;
            };
            let mut from = hub;
            if let Some(parent) = &subagent.parent
                && let Some(parent_place) = places.get(&(&agent.terminal, parent.as_str()))
            {
                from = *parent_place;
            }
            lines.push(SceneLine {
                from,
                to: *to,
                dashed: false,
                link: Link::Subagent {
                    terminal: agent.terminal.clone(),
                    id: subagent.id.clone(),
                    parent: subagent.parent.clone(),
                },
            });
        }
    }
    lines
}

fn box_half(scene_boxes: &[SceneBox], key: &BoxKey) -> (f32, f32) {
    let found = scene_boxes.iter().find(|one| one.key == *key);
    match found {
        Some(one) => (one.width / 2.0, BOX_HEIGHT / 2.0),
        None => (0.0, 0.0),
    }
}

fn exit_point(centre: Point, half: (f32, f32), toward: Point) -> Point {
    let dx = toward.0 - centre.0;
    let dy = toward.1 - centre.1;
    let mut reach = f32::INFINITY;
    if dx != 0.0 {
        reach = reach.min(half.0 / dx.abs());
    }
    if dy != 0.0 {
        reach = reach.min(half.1 / dy.abs());
    }
    if !reach.is_finite() {
        return centre;
    }
    (centre.0 + dx * reach, centre.1 + dy * reach)
}

fn visible_middle(from: Point, from_half: (f32, f32), to: Point, to_half: (f32, f32)) -> Point {
    let leaves_from = exit_point(from, from_half, to);
    let leaves_to = exit_point(to, to_half, from);
    let inside_from = (leaves_from.0 - from.0).hypot(leaves_from.1 - from.1);
    let inside_to = (leaves_to.0 - to.0).hypot(leaves_to.1 - to.1);
    let whole = (to.0 - from.0).hypot(to.1 - from.1);
    if inside_from + inside_to >= whole {
        return ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    }
    (
        (leaves_from.0 + leaves_to.0) / 2.0,
        (leaves_from.1 + leaves_to.1) / 2.0,
    )
}

fn talk_links(
    map: &AgentMap,
    layout: &Layout<BodyKey>,
    scene_boxes: &[SceneBox],
) -> (Vec<SceneLine>, Vec<SceneBadge>) {
    let mut lines = Vec::new();
    let mut badges = Vec::new();
    for (index, talk) in map.talks.iter().enumerate() {
        let (own, peer) = talk_ends(talk);
        let from_half = box_half(scene_boxes, &own);
        let to_half = box_half(scene_boxes, &peer);
        let own_key = BodyKey::from(own);
        let peer_key = BodyKey::from(peer);
        let Some(from) = layout.position(&own_key) else {
            continue;
        };
        let Some(to) = layout.position(&peer_key) else {
            continue;
        };
        lines.push(SceneLine {
            from,
            to,
            dashed: true,
            link: Link::Talk(index),
        });
        let newest = talk.messages.last();
        let mut digest = String::new();
        if let Some(message) = newest {
            digest = digest_of(message);
        }
        let middle = visible_middle(from, from_half, to, to_half);
        badges.push(SceneBadge {
            x: middle.0,
            y: middle.1,
            count: talk.messages.len(),
            digest,
            talk: index,
        });
    }
    (lines, badges)
}

#[cfg(test)]
mod tests {
    use super::super::geometry::{
        MAX_ARC_STEP, box_corners, convex_hull, gap_between, is_inside, nearest_on_outline,
        segments_cross,
    };
    use super::*;
    use taco_protocol::{MapAgent, MapMessage, MapSubagent, MapTalk};

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn agent_box(name: &str) -> AgentBox {
        AgentBox {
            terminal: terminal(name),
            name: name.to_string(),
            state: RowState::Idle,
            group: None,
        }
    }

    fn sub(id: &str, parent: Option<&str>, batch: u32) -> MapSubagent {
        MapSubagent {
            id: id.to_string(),
            parent: parent.map(str::to_string),
            description: None,
            brief: None,
            kind: None,
            batch,
            running: false,
            steps: 0,
            recent_steps: Vec::new(),
            report: None,
            started_ms: 0,
            stopped_ms: None,
        }
    }

    fn talk(from: &str, peer: MapPeer, messages: usize) -> MapTalk {
        let message = MapMessage {
            at_ms: 0,
            from_terminal: true,
            text: "hi".to_string(),
            summary: None,
        };
        MapTalk {
            terminal: terminal(from),
            peer,
            messages: vec![message; messages],
        }
    }

    fn settled(map: &AgentMap, boxes: &[AgentBox]) -> Scene {
        let bodies = bodies_for(map, boxes);
        let mut layout = Layout::new();
        layout.sync(&bodies.wanted, bodies.springs, bodies.ties);
        layout.settle(2000);
        scene_of(map, boxes, &layout)
    }

    fn dots_named<'a>(scene: &'a Scene, prefix: &str) -> Vec<&'a SceneDot> {
        scene
            .dots
            .iter()
            .filter(|dot| dot.id.starts_with(prefix))
            .collect()
    }

    fn apart(a: (f32, f32), b: (f32, f32)) -> f32 {
        (b.0 - a.0).hypot(b.1 - a.1)
    }

    fn is_box_key(key: &BodyKey) -> bool {
        matches!(key, BodyKey::Agent(_) | BodyKey::Outside(_))
    }

    #[test]
    fn a_batch_sits_in_one_short_arc_around_its_agent() {
        let mut subagents = Vec::new();
        for index in 0..3 {
            subagents.push(sub(&format!("a{index}"), None, 0));
        }
        subagents.push(sub("b0", None, 1));
        for index in 0..50 {
            subagents.push(sub(&format!("c{index}"), None, 2));
        }
        let map = AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents,
            }],
            talks: Vec::new(),
        };
        let scene = settled(&map, &[agent_box("t1")]);
        let centre = (scene.boxes[0].x, scene.boxes[0].y);

        let three = dots_named(&scene, "a");
        let one = dots_named(&scene, "b");
        let fifty = dots_named(&scene, "c");
        assert_eq!((three.len(), one.len(), fifty.len()), (3, 1, 50));

        for batch in [&three, &one, &fifty] {
            let first = apart(centre, (batch[0].x, batch[0].y));
            for dot in batch.iter() {
                let reach = apart(centre, (dot.x, dot.y));
                assert!((reach - first).abs() < 0.5, "{} is {reach} out", dot.id);
                assert!(reach >= 60.0, "{} is only {reach} from the box", dot.id);
            }
        }

        for pair in three.windows(2) {
            let gap = apart((pair[0].x, pair[0].y), (pair[1].x, pair[1].y));
            assert!((gap - ARC_GAP).abs() < 1.0, "neighbours {gap} apart");
        }

        for pair in fifty.windows(2) {
            let first = (pair[0].y - centre.1).atan2(pair[0].x - centre.0);
            let second = (pair[1].y - centre.1).atan2(pair[1].x - centre.0);
            let mut turn = (second - first).abs();
            if turn > std::f32::consts::PI {
                turn = std::f32::consts::TAU - turn;
            }
            assert!(turn <= MAX_ARC_STEP + 1e-3, "neighbours {turn} rad apart");
        }

        let middle = (three[1].x, three[1].y);
        let lone = (one[0].x, one[0].y);
        assert!(apart(middle, lone) > 40.0);
    }

    #[test]
    fn only_agents_with_a_box_are_drawn_and_talks_join_their_two_ends() {
        let map = AgentMap {
            agents: vec![
                MapAgent {
                    terminal: terminal("t1"),
                    subagents: vec![sub("s1", None, 0), sub("s2", Some("s1"), 1)],
                },
                MapAgent {
                    terminal: terminal("t9"),
                    subagents: vec![sub("x1", None, 0)],
                },
            ],
            talks: vec![
                talk("t1", MapPeer::Terminal(terminal("t2")), 2),
                talk("t1", MapPeer::Outside("code-x".to_string()), 3),
                talk("t9", MapPeer::Terminal(terminal("t2")), 1),
            ],
        };
        let boxes = [agent_box("t1"), agent_box("t2")];

        let Bodies {
            wanted, springs, ..
        } = bodies_for(&map, &boxes);
        let t9_bodies = wanted.iter().any(|one| match &one.key {
            BodyKey::Agent(id) => *id == terminal("t9"),
            BodyKey::Batch { terminal: id, .. } => *id == terminal("t9"),
            BodyKey::Outside(_) => false,
        });
        assert!(!t9_bodies);
        let outside = BodyKey::Outside("code-x".to_string());
        assert!(wanted.iter().any(|one| one.key == outside));
        let talk_springs = springs
            .iter()
            .filter(|spring| is_box_key(&spring.from) && is_box_key(&spring.to))
            .count();
        assert_eq!(talk_springs, 2);

        let long_name = "claude: rework the billing platform lock and its retries";
        let named = [
            AgentBox {
                name: long_name.to_string(),
                ..agent_box("t1")
            },
            agent_box("t2"),
        ];
        let sized = bodies_for(&map, &named).wanted;
        let radius_of = |id: &str| {
            let key = BodyKey::Agent(terminal(id));
            let body = sized.iter().find(|one| one.key == key).unwrap();
            body.radius
        };
        assert!(radius_of("t1") > radius_of("t2"));

        let scene = settled(&map, &boxes);
        assert_eq!(scene.boxes.len(), 3);
        let dashed = scene.lines.iter().filter(|line| line.dashed).count();
        assert_eq!(dashed, 2);
        let badges: Vec<(usize, usize)> = scene
            .badges
            .iter()
            .map(|badge| (badge.count, badge.talk))
            .collect();
        assert_eq!(badges, vec![(2, 0), (3, 1)]);

        let first = scene.dots.iter().find(|dot| dot.id == "s1").unwrap();
        let second = scene.dots.iter().find(|dot| dot.id == "s2").unwrap();
        let into_second = scene
            .lines
            .iter()
            .find(|line| !line.dashed && line.to == (second.x, second.y))
            .unwrap();
        assert_eq!(into_second.from, (first.x, first.y));
    }

    #[test]
    fn a_line_says_which_subagent_or_talk_it_joins() {
        let map = AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents: vec![sub("s1", None, 0), sub("s2", Some("s1"), 1)],
            }],
            talks: vec![
                talk("t9", MapPeer::Terminal(terminal("t1")), 1),
                talk("t1", MapPeer::Terminal(terminal("t2")), 1),
                talk("t2", MapPeer::Outside("code-x".to_string()), 1),
            ],
        };
        let scene = settled(&map, &[agent_box("t1"), agent_box("t2")]);

        let mut subagent_links = Vec::new();
        for line in &scene.lines {
            if let Link::Subagent {
                terminal,
                id,
                parent,
            } = &line.link
            {
                subagent_links.push((terminal.clone(), id.clone(), parent.clone()));
            }
        }
        let expected = vec![
            (terminal("t1"), "s1".to_string(), None),
            (terminal("t1"), "s2".to_string(), Some("s1".to_string())),
        ];
        assert_eq!(subagent_links, expected);

        let centre_of = |key: BoxKey| {
            let found = scene.boxes.iter().find(|one| one.key == key).unwrap();
            (found.x, found.y)
        };
        let mut joined = Vec::new();
        for line in scene.lines.iter().filter(|line| line.dashed) {
            let Link::Talk(index) = line.link else {
                panic!("a dashed line that is not a talk");
            };
            let talk = &map.talks[index];
            let own = centre_of(BoxKey::Agent(talk.terminal.clone()));
            let peer_key = match &talk.peer {
                MapPeer::Terminal(id) => BoxKey::Agent(id.clone()),
                MapPeer::Outside(name) => BoxKey::Outside(name.clone()),
            };
            let peer = centre_of(peer_key);
            assert_eq!((line.from, line.to), (own, peer), "talk {index}");
            joined.push(index);
        }
        assert_eq!(joined, vec![1, 2]);
    }

    #[test]
    fn a_dots_label_faces_away_from_its_agent_and_a_nested_batch_sits_farther_out() {
        let member = sub("s1", None, 0);
        let members = [&member];
        let hub = (0.0, 0.0);
        let left = arc_dots(
            &terminal("t1"),
            &members,
            hub,
            (-100.0, 0.0),
            MIN_ARC_RADIUS,
        );
        let right = arc_dots(&terminal("t1"), &members, hub, (100.0, 0.0), MIN_ARC_RADIUS);
        assert!(left[0].label_on_left);
        assert!(!right[0].label_on_left);

        let map = AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents: vec![sub("top", None, 0), sub("nested", Some("top"), 1)],
            }],
            talks: Vec::new(),
        };
        let scene = settled(&map, &[agent_box("t1")]);
        let centre = (scene.boxes[0].x, scene.boxes[0].y);
        let top = dots_named(&scene, "top");
        let nested = dots_named(&scene, "nested");
        let top_reach = apart(centre, (top[0].x, top[0].y));
        let nested_reach = apart(centre, (nested[0].x, nested[0].y));
        assert!(
            nested_reach > top_reach,
            "nested at {nested_reach}, top-level at {top_reach}"
        );
    }

    #[test]
    fn a_crowded_agent_has_room_for_every_dot() {
        let mut subagents = Vec::new();
        for batch in 0..40 {
            for index in 0..5 {
                subagents.push(sub(&format!("b{batch}-{index}"), None, batch));
            }
        }
        let map = AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents,
            }],
            talks: Vec::new(),
        };
        let scene = settled(&map, &[agent_box("t1")]);
        for dot in &scene.dots {
            assert!(dot.x.is_finite() && dot.y.is_finite());
        }
        for (index, first) in scene.dots.iter().enumerate() {
            for second in &scene.dots[index + 1..] {
                let between = apart((first.x, first.y), (second.x, second.y));
                assert!(
                    between >= DOT_SIZE,
                    "{} and {} are {between} apart",
                    first.id,
                    second.id
                );
            }
        }
    }

    #[test]
    fn grouped_agents_get_springs_sized_by_their_boxes_and_a_region_per_group() {
        let in_group = |id: &str, place: usize| {
            Some(BoxGroup {
                id: TabGroupId(id.to_string()),
                name: id.to_string(),
                place,
            })
        };
        let long_name = "claude: rework the billing platform lock";
        let boxes = [
            AgentBox {
                name: long_name.to_string(),
                group: in_group("billing", 0),
                ..agent_box("t1")
            },
            AgentBox {
                group: in_group("billing", 0),
                ..agent_box("t2")
            },
            AgentBox {
                group: in_group("solo", 1),
                ..agent_box("t3")
            },
            agent_box("t4"),
        ];
        let map = AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents: vec![sub("s1", None, 0)],
            }],
            talks: Vec::new(),
        };

        let bodies = bodies_for(&map, &boxes);
        let between_agents: Vec<_> = bodies
            .springs
            .iter()
            .filter(|spring| is_box_key(&spring.from) && is_box_key(&spring.to))
            .collect();
        assert_eq!(between_agents.len(), 1);
        let only = between_agents[0];
        assert_eq!(only.from, BodyKey::Agent(terminal("t1")));
        assert_eq!(only.to, BodyKey::Agent(terminal("t2")));
        let halves = box_width(long_name) / 2.0 + box_width("t2") / 2.0;
        assert_eq!(only.length, GROUP_GAP + halves);

        let hubs = &bodies.ties.hubs;
        let hub_of = |name: &str| {
            let key = BodyKey::Agent(terminal(name));
            hubs.iter().find(|one| one.key == key).unwrap()
        };
        assert_eq!(hub_of("t1").region, hub_of("t2").region);
        assert_eq!(hub_of("t1").padding, GROUP_PADDING);
        assert_eq!(hub_of("t2").padding, GROUP_PADDING);
        assert_ne!(hub_of("t3").region, hub_of("t1").region);
        assert_ne!(hub_of("t4").region, hub_of("t3").region);
        assert_eq!(hub_of("t4").padding, 0.0);
        let batch = BodyKey::Batch {
            terminal: terminal("t1"),
            parent: None,
            batch: 0,
        };
        let fan_keys: Vec<_> = hub_of("t1")
            .fans
            .iter()
            .map(|fan| fan.key.clone())
            .collect();
        assert_eq!(fan_keys, vec![batch]);
        assert!(hub_of("t2").fans.is_empty());

        let scene = settled(&map, &boxes);
        let group_of = |name: &str| {
            let key = BoxKey::Agent(terminal(name));
            let found = scene.boxes.iter().find(|one| one.key == key).unwrap();
            found.group.clone()
        };
        assert_eq!(group_of("t1").as_deref(), Some("billing"));
        assert_eq!(group_of("t3").as_deref(), Some("solo"));
        assert_eq!(group_of("t4"), None);
    }

    #[test]
    fn an_outside_agent_ends_clear_of_the_region_of_the_agent_it_talks_to() {
        let group = BoxGroup {
            id: TabGroupId("g".to_string()),
            name: "g".to_string(),
            place: 0,
        };
        let mut first = agent_box("t1");
        first.group = Some(group.clone());
        let mut second = agent_box("t2");
        second.group = Some(group);
        let map = AgentMap {
            agents: Vec::new(),
            talks: vec![talk("t1", MapPeer::Outside("visitor".to_string()), 1)],
        };
        let scene = settled(&map, &[first, second]);
        let visitor = scene
            .boxes
            .iter()
            .find(|one| one.key == BoxKey::Outside("visitor".to_string()))
            .unwrap();
        let mut corners = Vec::new();
        for one in scene.boxes.iter().filter(|one| one.group.is_some()) {
            let own = box_corners((one.x, one.y), one.width / 2.0, BOX_HEIGHT / 2.0);
            corners.extend(own);
        }
        let region = convex_hull(&corners);
        let nearest = nearest_on_outline(&region, (visitor.x, visitor.y));
        let off = apart(nearest, (visitor.x, visitor.y));
        assert!(!is_inside(&region, (visitor.x, visitor.y)));
        assert!(off >= GROUP_PADDING, "the visitor is {off} from the region");
    }

    #[test]
    fn a_pill_sits_in_the_gap_between_the_boxes_and_between_the_centres_when_they_overlap() {
        let wide = (150.0, BOX_HEIGHT / 2.0);
        let narrow = (36.0, BOX_HEIGHT / 2.0);
        let gap = visible_middle((0.0, 0.0), wide, (400.0, 0.0), narrow);
        assert_eq!(gap, (257.0, 0.0));

        let touching = visible_middle((0.0, 0.0), narrow, (50.0, 0.0), narrow);
        assert_eq!(touching, (25.0, 0.0));
    }

    fn random_map(seed: u32) -> (AgentMap, Vec<AgentBox>) {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(12_345);
        let mut below = |limit: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) % limit
        };

        let mut boxes = Vec::new();
        let mut agents = Vec::new();
        let groups = 2 + below(3);
        for group in 0..groups {
            let members = 1 + below(3);
            for member in 0..members {
                let name = format!("g{group}m{member}");
                let mut one = agent_box(&name);
                one.group = Some(BoxGroup {
                    id: TabGroupId(format!("g{group}")),
                    name: format!("g{group}"),
                    place: group as usize,
                });
                boxes.push(one);

                let mut subagents = Vec::new();
                let batches = below(5);
                for batch in 0..batches {
                    let size = 1 + below(4);
                    for dot in 0..size {
                        subagents.push(sub(&format!("b{batch}-{dot}"), None, batch));
                    }
                }
                agents.push(MapAgent {
                    terminal: terminal(&name),
                    subagents,
                });
            }
        }

        let mut talks: Vec<MapTalk> = Vec::new();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        let lines = 2 + below(3);
        let count = boxes.len() as u32;
        for _ in 0..lines {
            let from = below(count) as usize;
            let to = below(count) as usize;
            let known = joined.contains(&(from, to)) || joined.contains(&(to, from));
            if from == to || known {
                continue;
            }
            joined.push((from, to));
            let peer = MapPeer::Terminal(boxes[to].terminal.clone());
            talks.push(talk(&boxes[from].name, peer, 1));
        }
        (AgentMap { agents, talks }, boxes)
    }

    #[test]
    fn on_random_maps_no_two_regions_overlap_and_no_two_arcs_share_a_place() {
        for seed in 0..8 {
            let (map, boxes) = random_map(seed);
            let scene = settled(&map, &boxes);

            let mut names: Vec<String> = Vec::new();
            let mut points: Vec<Vec<Point>> = Vec::new();
            for one in &scene.boxes {
                let Some(group) = &one.group else {
                    continue;
                };
                let BoxKey::Agent(own) = &one.key else {
                    continue;
                };
                let known = names.iter().position(|name| name == group);
                let index = match known {
                    Some(index) => index,
                    None => {
                        names.push(group.clone());
                        points.push(Vec::new());
                        names.len() - 1
                    }
                };
                let corners = box_corners((one.x, one.y), one.width / 2.0, BOX_HEIGHT / 2.0);
                points[index].extend(corners);
                for dot in scene.dots.iter().filter(|dot| dot.terminal == *own) {
                    points[index].push((dot.x, dot.y));
                }
            }
            let regions: Vec<Vec<Point>> = points.iter().map(|one| convex_hull(one)).collect();
            for (index, first) in regions.iter().enumerate() {
                for (offset, second) in regions[index + 1..].iter().enumerate() {
                    let (between, _) = gap_between(first, second);
                    let other = &names[index + 1 + offset];
                    assert!(
                        between >= 2.0 * GROUP_PADDING - 1.0,
                        "seed {seed}: {} and {other} are {between} apart",
                        names[index]
                    );
                }
            }

            for (index, first) in scene.dots.iter().enumerate() {
                for second in &scene.dots[index + 1..] {
                    let first_batch = first.id.split('-').next();
                    let second_batch = second.id.split('-').next();
                    if first.terminal != second.terminal || first_batch == second_batch {
                        continue;
                    }
                    let between = apart((first.x, first.y), (second.x, second.y));
                    assert!(
                        between >= DOT_SIZE,
                        "seed {seed}: {} and {} of one agent are {between} apart",
                        first.id,
                        second.id
                    );
                }
            }
        }
    }

    fn settle_with(layout: &mut Layout<BodyKey>, map: &AgentMap, boxes: &[AgentBox]) {
        let bodies = bodies_for(map, boxes);
        layout.sync(&bodies.wanted, bodies.springs, bodies.ties);
        layout.settle(3000);
    }

    fn crossing_dashed_lines(scene: &Scene) -> usize {
        let dashed: Vec<&SceneLine> = scene.lines.iter().filter(|line| line.dashed).collect();
        let mut crossings = 0;
        for (index, first) in dashed.iter().enumerate() {
            for second in &dashed[index + 1..] {
                let share_an_end = first.from == second.from
                    || first.from == second.to
                    || first.to == second.from
                    || first.to == second.to;
                if share_an_end {
                    continue;
                }
                if segments_cross(first.from, first.to, second.from, second.to) {
                    crossings += 1;
                }
            }
        }
        crossings
    }

    #[test]
    fn a_group_restored_at_once_untangles_from_lines_added_later_in_every_order() {
        // Three agents of one group arrive together with their two lines, as a saved map does. A fourth in another group, its subagent, and a line to it from two of the three then follow one at a time.
        let boxed = |name: &str, width: usize, group: &str, place: usize| AgentBox {
            terminal: terminal(name),
            name: "n".repeat(width),
            state: RowState::Idle,
            group: Some(BoxGroup {
                id: TabGroupId(group.to_string()),
                name: group.to_string(),
                place,
            }),
        };
        let batch_of_three = |name: &str| MapAgent {
            terminal: terminal(name),
            subagents: vec![sub("a0", None, 0), sub("a1", None, 0), sub("a2", None, 0)],
        };
        let line = |from: &str, to: &str| talk(from, MapPeer::Terminal(terminal(to)), 1);
        let orders = [
            ["wide", "short", "mid"],
            ["wide", "mid", "short"],
            ["short", "wide", "mid"],
            ["short", "mid", "wide"],
            ["mid", "wide", "short"],
            ["mid", "short", "wide"],
        ];

        for order in orders {
            for mid_line_first in [true, false] {
                let mut boxes = Vec::new();
                for name in order {
                    let width = match name {
                        "wide" => 34,
                        "short" => 10,
                        _ => 29,
                    };
                    boxes.push(boxed(name, width, "restored", 0));
                }
                let mut talks = vec![line("mid", "wide"), line("short", "wide")];
                if !mid_line_first {
                    talks.reverse();
                }
                let mut map = AgentMap {
                    agents: vec![batch_of_three("wide"), batch_of_three("mid")],
                    talks,
                };
                let mut layout = Layout::new();
                settle_with(&mut layout, &map, &boxes);

                boxes.push(boxed("other", 28, "new", 1));
                settle_with(&mut layout, &map, &boxes);
                map.agents.push(MapAgent {
                    terminal: terminal("other"),
                    subagents: vec![sub("a0", None, 0)],
                });
                settle_with(&mut layout, &map, &boxes);
                map.talks.push(line("short", "other"));
                settle_with(&mut layout, &map, &boxes);
                map.talks.push(line("mid", "other"));
                settle_with(&mut layout, &map, &boxes);

                let scene = scene_of(&map, &boxes, &layout);
                let crossings = crossing_dashed_lines(&scene);
                assert_eq!(
                    crossings, 0,
                    "arriving as {order:?}, mid's line first {mid_line_first}"
                );
            }
        }
    }

    #[test]
    fn two_busy_agents_that_talk_keep_their_rings_apart() {
        let busy = |name: &str| {
            let mut subagents = Vec::new();
            for batch in 0..8 {
                for dot in 0..3 {
                    subagents.push(sub(&format!("b{batch}-{dot}"), None, batch));
                }
            }
            MapAgent {
                terminal: terminal(name),
                subagents,
            }
        };
        let map = AgentMap {
            agents: vec![busy("t1"), busy("t2")],
            talks: vec![talk("t1", MapPeer::Terminal(terminal("t2")), 1)],
        };
        let scene = settled(&map, &[agent_box("t1"), agent_box("t2")]);

        let mut reaches = Vec::new();
        for one in &scene.boxes {
            let BoxKey::Agent(own) = &one.key else {
                continue;
            };
            let mut reach = 0.0_f32;
            for dot in scene.dots.iter().filter(|dot| dot.terminal == *own) {
                let from_agent = apart((one.x, one.y), (dot.x, dot.y));
                reach = reach.max(from_agent);
            }
            reaches.push(reach);
        }
        let first = (scene.boxes[0].x, scene.boxes[0].y);
        let second = (scene.boxes[1].x, scene.boxes[1].y);
        let between = apart(first, second);
        let rings = reaches[0] + reaches[1];
        assert!(
            between > rings,
            "the agents are {between} apart, their rings reach {rings} together"
        );
    }

    #[test]
    fn a_talks_digest_is_its_newest_summary_or_its_opening_words() {
        let message = |text: &str, summary: Option<&str>| MapMessage {
            at_ms: 0,
            from_terminal: true,
            text: text.to_string(),
            summary: summary.map(str::to_string),
        };
        let summed_up = message(
            "Can you check the retry change before I push it?",
            Some("Ask review-pr to check the retry change"),
        );
        assert_eq!(
            digest_of(&summed_up),
            "Ask review-pr to check the retry change"
        );
        let long = message("The flaky retry test is quarantined on CI now", None);
        assert_eq!(digest_of(&long), "The flaky retry test is quarantined…");
        let short = message("Rebased onto main, thanks", None);
        assert_eq!(digest_of(&short), "Rebased onto main, thanks");

        let map = AgentMap {
            agents: Vec::new(),
            talks: vec![MapTalk {
                terminal: terminal("t1"),
                peer: MapPeer::Terminal(terminal("t2")),
                messages: vec![summed_up, short],
            }],
        };
        let scene = settled(&map, &[agent_box("t1"), agent_box("t2")]);
        assert_eq!(scene.badges[0].digest, "Rebased onto main, thanks");
    }
}
