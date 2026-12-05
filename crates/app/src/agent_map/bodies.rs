use taco_protocol::{AgentMap, MapAgent, MapTalk, TerminalId};

use super::geometry::ARC_GAP;
use super::groups::{GROUP_LABEL_GAP, GROUP_LABEL_HEIGHT, GROUP_PADDING};
use super::layout::{
    Fan, Hub, LINE_CLEARANCE, Line, NEW_BODY_DISTANCE, SPOKE_GAP, Spring, Ties, Wanted,
};
use super::scene::{
    AgentBox, BOX_HEIGHT, BodyKey, BoxKey, MIN_ARC_RADIUS, batch_key, batches_of, box_width,
    extra_reach, is_boxed, members_by_group, talk_ends,
};

// Clearance added to half a box's width for its body in the layout.
const BOX_ROOM_MARGIN: f32 = 12.0;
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
pub(super) const GROUP_GAP: f32 = 60.0;
const GROUP_STRENGTH: f32 = 0.35;

/// What the layout simulates for a map: its bodies, the springs between them, and the shapes and lines its rules read.
pub(crate) struct Bodies {
    pub(crate) wanted: Vec<Wanted<BodyKey>>,
    pub(crate) springs: Vec<Spring<BodyKey>>,
    pub(crate) ties: Ties<BodyKey>,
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

fn box_room(name: &str, least: f32) -> f32 {
    let half = box_width(name) / 2.0;
    let room = half + BOX_ROOM_MARGIN;
    room.max(least)
}

fn hub_for(
    one: &AgentBox,
    map: &AgentMap,
    boxes: &[AgentBox],
    members: &[Vec<&AgentBox>],
    placed: usize,
) -> Hub<BodyKey> {
    let (fans, least_arc) = fans_and_least_arc(one, map, boxes);
    let (region, padding, name_room) = region_padding_and_name_room(one, members, placed);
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

fn fans_and_least_arc(
    one: &AgentBox,
    map: &AgentMap,
    boxes: &[AgentBox],
) -> (Vec<Fan<BodyKey>>, f32) {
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
    (fans, least_arc)
}

fn region_padding_and_name_room(
    one: &AgentBox,
    members: &[Vec<&AgentBox>],
    placed: usize,
) -> (usize, f32, f32) {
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
    (region, padding, name_room)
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
            add_outside(label, &peer, &hub, group_count, wanted, hubs);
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

fn add_outside(
    label: &str,
    peer: &BodyKey,
    hub: &BodyKey,
    group_count: usize,
    wanted: &mut Vec<Wanted<BodyKey>>,
    hubs: &mut Vec<Hub<BodyKey>>,
) {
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
