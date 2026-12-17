use std::collections::{BTreeMap, HashMap};

use taco_protocol::{
    AgentMap, GONE_AT, MapAgent, MapMessage, MapPeer, MapSubagent, MapTalk, RowState, TALK_CAP,
    TabGroupId, TerminalId,
};

use super::geometry::{Point, arc_angles, arc_of, arc_point};
use super::groups::{SceneGroup, groups_in};
use super::layout::Layout;

pub(crate) const BOX_MIN_WIDTH: f32 = 72.0;
pub(crate) const BOX_MAX_WIDTH: f32 = 320.0;
pub(crate) const BOX_HEIGHT: f32 = 30.0;
// A box's state mark and the padding around its name.
const BOX_FRAME_WIDTH: f32 = 36.0;
// A rough advance per glyph at the box's text size; a box's real width is its content's.
const BOX_GLYPH_ADVANCE: f32 = 6.6;
// The half width of box the arcs were tuned for; a wider box pushes its arcs out by the excess.
const ARC_BOX_HALF_WIDTH: f32 = 84.0;
pub(crate) const DOT_SIZE: f32 = 20.0;
pub(super) const MIN_ARC_RADIUS: f32 = 88.0;
pub(crate) const UNNAMED_SUBAGENT: &str = "subagent";
const DIGEST_WORDS: usize = 6;
pub(crate) const CUT_MARK: &str = "…";
const PALE_FROM: f32 = 0.4;
const FAINTEST: f32 = 0.15;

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
    pub(crate) linked: bool,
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
    /// How dark the dot is drawn, from 0 to 1.
    pub(crate) alpha: f32,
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
    /// How dark the line is drawn, from 0 to 1.
    pub(crate) alpha: f32,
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
    /// How dark the talk's line is drawn, from 0 to 1.
    pub(crate) alpha: f32,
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

impl From<BoxKey> for BodyKey {
    fn from(key: BoxKey) -> Self {
        match key {
            BoxKey::Agent(terminal) => BodyKey::Agent(terminal),
            BoxKey::Outside(label) => BodyKey::Outside(label),
        }
    }
}

/// How dark a line of this strength is drawn: 0 at `GONE_AT`, full at `full_at` (1 for a subagent, `TALK_CAP` for a talk).
pub(crate) fn alpha_of(strength: f32, full_at: f32) -> f32 {
    let fade = (strength - GONE_AT) / (PALE_FROM - GONE_AT);
    let fade = fade.clamp(0.0, 1.0);
    let level = strength.min(full_at) / full_at;
    fade * (FAINTEST + (1.0 - FAINTEST) * level)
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
    let (talk_lines, badges) = talk_links(map, boxes, layout, &scene_boxes);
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

pub(super) fn linked_box<'a>(boxes: &'a [AgentBox], terminal: &TerminalId) -> Option<&'a AgentBox> {
    boxes
        .iter()
        .find(|one| one.linked && one.terminal == *terminal)
}

// Filter at layout and drawing time so hiding a talk never renumbers the other map targets.
pub(super) fn drawn_ends(talk: &MapTalk, boxes: &[AgentBox]) -> Option<(BoxKey, BoxKey)> {
    linked_box(boxes, &talk.terminal)?;
    if let MapPeer::Terminal(other) = &talk.peer {
        linked_box(boxes, other)?;
    }
    let ends = talk_ends(talk);
    Some(ends)
}

pub(super) fn extra_reach(boxes: &[AgentBox], terminal: &TerminalId) -> Option<f32> {
    let one = linked_box(boxes, terminal)?;
    let half = box_width(&one.name) / 2.0;
    let beyond = half - ARC_BOX_HALF_WIDTH;
    Some(beyond.max(0.0))
}

pub(super) fn batches_of(agent: &MapAgent) -> BTreeMap<BatchId, Vec<&MapSubagent>> {
    let mut batches: BTreeMap<BatchId, Vec<&MapSubagent>> = BTreeMap::new();
    for subagent in &agent.subagents {
        let id = (subagent.parent.clone(), subagent.batch);
        batches.entry(id).or_default().push(subagent);
    }
    batches
}

pub(super) fn batch_key(terminal: &TerminalId, id: &BatchId) -> BodyKey {
    BodyKey::Batch {
        terminal: terminal.clone(),
        parent: id.0.clone(),
        batch: id.1,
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
            let ticks = map.ticks_of(&agent.terminal);
            dots.extend(arc_dots(
                &agent.terminal,
                &members,
                ticks,
                hub,
                anchor,
                least,
            ));
        }
    }
    dots
}

fn arc_dots(
    terminal: &TerminalId,
    members: &[&MapSubagent],
    ticks: u64,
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
        let strength = member.strength(ticks);
        dots.push(SceneDot {
            terminal: terminal.clone(),
            id: member.id.clone(),
            x: place.0,
            y: place.1,
            running: member.running,
            label,
            label_on_left: angle.cos() < 0.0,
            alpha: alpha_of(strength, 1.0),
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
        let ticks = map.ticks_of(&agent.terminal);
        for subagent in &agent.subagents {
            let Some(to) = places.get(&(&agent.terminal, subagent.id.as_str())) else {
                continue;
            };
            let strength = subagent.strength(ticks);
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
                alpha: alpha_of(strength, 1.0),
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
    boxes: &[AgentBox],
    layout: &Layout<BodyKey>,
    scene_boxes: &[SceneBox],
) -> (Vec<SceneLine>, Vec<SceneBadge>) {
    let mut lines = Vec::new();
    let mut badges = Vec::new();
    for (index, talk) in map.talks.iter().enumerate() {
        let Some((own, peer)) = drawn_ends(talk, boxes) else {
            continue;
        };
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
        let alpha = alpha_of(talk.strength(map), TALK_CAP);
        lines.push(SceneLine {
            from,
            to,
            dashed: true,
            link: Link::Talk(index),
            alpha,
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
            alpha,
        });
    }
    (lines, badges)
}

#[cfg(test)]
mod tests;
