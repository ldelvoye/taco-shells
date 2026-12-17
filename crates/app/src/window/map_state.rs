use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::Context;
use taco_protocol::{
    AgentMap, DrawnState, LookPlace, MapPeer, MapSubagent, Row, RowState, TabGroup, TerminalId,
};
use taco_rules::selected_terminal;

use super::WindowView;
use crate::agent_map::bodies::bodies_for;
use crate::agent_map::camera::Camera;
use crate::agent_map::flow::{FLOW_DASH, FLOW_GAP, any_flows};
use crate::agent_map::layout::Layout;
use crate::agent_map::look::Viewed;
use crate::agent_map::scene::{AgentBox, BodyKey, BoxGroup, Scene, scene_of};
use crate::agent_map::view::{MapInput, Recorded, cluster_camera, everything_camera};
use crate::motion::progress;
use crate::row_name::row_name;

const GLIDE_TIME: Duration = Duration::from_millis(350);
const FLOW_STEPS: u32 = 8;
const FLOW_TICK: Duration = Duration::from_millis(60);
const TICKS_PER_FRAME: usize = 2;
// More than the steps a layout takes to cool from a wake, the 600 it may hold for a tangle included.
const SETTLE_TICKS: usize = 1200;
// How far a press travels, across and down together, before it is a drag and not a click.
const CLICK_TRAVEL: f32 = 4.0;
const PINNED_ID: &str = "agent-map-pinned";
const FULL_ID: &str = "agent-map-full";
const UNMEASURED_CAMERA: Camera = Camera {
    zoom: 1.0,
    offset_x: 0.0,
    offset_y: 0.0,
};
const UNMEASURED_SCENE: Scene = Scene {
    boxes: Vec::new(),
    dots: Vec::new(),
    lines: Vec::new(),
    badges: Vec::new(),
    groups: Vec::new(),
};

/// Which drawing of the map a change acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapPlace {
    Pinned,
    Full,
}

struct Glide {
    from: Camera,
    since: Instant,
}

struct MapDrag {
    start: (f32, f32),
    camera: Camera,
    moved: bool,
}

struct PlaceState {
    camera: Option<Camera>,
    /// True while the camera keeps the selected agent's cluster in view by itself; a drag or a zoom by hand makes it false until another terminal is selected.
    follows: bool,
    /// The selection the camera last turned to, so that a new one is noticed.
    centred_for: Option<TerminalId>,
    glide: Option<Glide>,
    drag: Option<MapDrag>,
    hovered: bool,
    recorded: Rc<Recorded>,
}

/// The map's layout, this frame's scene, its cameras, and what the user has done to it.
pub(super) struct MapState {
    layout: Layout<BodyKey>,
    source: Rc<AgentMap>,
    status_only: BTreeSet<TerminalId>,
    /// Whether the workspace has sent its first map.
    map_received: bool,
    /// Whether the first map has been placed at rest in one go; every later change settles live, a few steps a frame.
    opened_at_rest: bool,
    new_map: bool,
    boxes: Vec<AgentBox>,
    scene: Rc<Scene>,
    pinned: PlaceState,
    full: PlaceState,
    /// Whether the map is shown in the middle, in place of the terminal.
    pub(super) full_open: bool,
    /// The subagent the log is narrowed to, by its terminal and id.
    narrowed: Option<(TerminalId, String)>,
    /// How far the marching lines have moved, counted in steps and not read from the clock, so the same render arguments give the same image.
    flow_steps: u32,
}

impl MapPlace {
    /// The element id of this drawing of the map, from which its parts' ids are made.
    pub(crate) fn element_id(self) -> &'static str {
        match self {
            MapPlace::Pinned => PINNED_ID,
            MapPlace::Full => FULL_ID,
        }
    }
}

impl PlaceState {
    fn new() -> Self {
        Self {
            camera: None,
            follows: true,
            centred_for: None,
            glide: None,
            drag: None,
            hovered: false,
            recorded: Rc::default(),
        }
    }

    fn measured_size(&self) -> Option<(f32, f32)> {
        let size = self.recorded.bounds.get().size;
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        if width > 0.0 && height > 0.0 {
            Some((width, height))
        } else {
            None
        }
    }

    fn note_drawn(&mut self) -> bool {
        let drawn = self.recorded.drawn.replace(false);
        self.recorded.seen.set(drawn);
        if !drawn {
            self.hovered = false;
            self.drag = None;
        }
        drawn
    }

    fn taken_by_hand(&mut self, camera: Camera) {
        self.camera = Some(camera);
        self.follows = false;
        self.glide = None;
    }

    fn aim(
        &mut self,
        target: Option<Camera>,
        terminal: &TerminalId,
        now: Instant,
        reduce_motion: bool,
    ) -> bool {
        let reselected = self.centred_for.as_ref() != Some(terminal);
        if reselected {
            self.centred_for = Some(terminal.clone());
            self.follows = true;
            self.glide = None;
            if let Some(from) = self.camera
                && !reduce_motion
            {
                self.glide = Some(Glide { from, since: now });
            }
        }
        let Some(target) = target else {
            return false;
        };
        if !self.follows {
            return false;
        }
        let Some(glide) = &self.glide else {
            self.camera = Some(target);
            return false;
        };
        let amount = progress(glide.since, now, GLIDE_TIME, reduce_motion);
        let between = glide.from.between(target, amount);
        self.camera = Some(between);
        if amount >= 1.0 {
            self.glide = None;
            return false;
        }
        true
    }
}

fn visible_map(source: &Rc<AgentMap>, hidden: &BTreeSet<TerminalId>) -> Rc<AgentMap> {
    if hidden.is_empty() {
        return source.clone();
    }
    let mut map = AgentMap::default();
    for agent in &source.agents {
        if !hidden.contains(&agent.terminal) {
            map.agents.push(agent.clone());
        }
    }
    for talk in &source.talks {
        if hidden.contains(&talk.terminal) {
            continue;
        }
        if let MapPeer::Terminal(peer) = &talk.peer
            && hidden.contains(peer)
        {
            continue;
        }
        map.talks.push(talk.clone());
    }
    map.ticks = source.ticks.clone();
    Rc::new(map)
}

impl MapState {
    /// A map with nothing laid out and no camera yet.
    pub(super) fn new() -> Self {
        Self {
            layout: Layout::new(),
            source: Rc::default(),
            status_only: BTreeSet::new(),
            map_received: false,
            opened_at_rest: false,
            new_map: false,
            boxes: Vec::new(),
            scene: Rc::default(),
            pinned: PlaceState::new(),
            full: PlaceState::new(),
            full_open: false,
            narrowed: None,
            flow_steps: 0,
        }
    }

    fn drawn_last_frame(&self) -> bool {
        self.pinned.recorded.seen.get() || self.full.recorded.seen.get()
    }

    fn place(&self, place: MapPlace) -> &PlaceState {
        match place {
            MapPlace::Pinned => &self.pinned,
            MapPlace::Full => &self.full,
        }
    }

    fn place_mut(&mut self, place: MapPlace) -> &mut PlaceState {
        match place {
            MapPlace::Pinned => &mut self.pinned,
            MapPlace::Full => &mut self.full,
        }
    }

    fn note_new_map(&mut self) {
        self.map_received = true;
        self.new_map = true;
    }

    fn advance(&mut self, map: &AgentMap, boxes: Vec<AgentBox>, reduce_motion: bool) -> bool {
        let pinned_drawn = self.pinned.note_drawn();
        let full_drawn = self.full.note_drawn();
        let drawn = pinned_drawn || full_drawn;

        let changed = self.take_in(map, boxes);
        let moved = self.step_layout(drawn, reduce_motion);
        if !self.opened_at_rest && self.map_received && self.layout.at_rest() {
            self.opened_at_rest = true;
        }
        if changed || moved {
            let scene = scene_of(map, &self.boxes, &self.layout);
            self.scene = Rc::new(scene);
        }
        moved && !self.layout.at_rest()
    }

    fn take_in(&mut self, map: &AgentMap, boxes: Vec<AgentBox>) -> bool {
        let changed = self.new_map || boxes != self.boxes;
        if changed {
            let bodies = bodies_for(map, &boxes);
            self.layout
                .sync(&bodies.wanted, bodies.springs, bodies.ties);
            self.boxes = boxes;
            self.new_map = false;
        }
        changed
    }

    /// Puts a map that arrived since the last frame into the scene, without stepping the layout.
    fn catch_up(&mut self, map: &AgentMap, boxes: Vec<AgentBox>) {
        if self.take_in(map, boxes) {
            let scene = scene_of(map, &self.boxes, &self.layout);
            self.scene = Rc::new(scene);
        }
    }

    fn step_layout(&mut self, drawn: bool, reduce_motion: bool) -> bool {
        if !drawn || self.layout.at_rest() {
            return false;
        }
        if reduce_motion || !self.opened_at_rest {
            self.layout.settle(SETTLE_TICKS);
            return true;
        }
        let pointer_on_a_map = self.pinned.hovered || self.full.hovered;
        if pointer_on_a_map {
            return false;
        }
        for _ in 0..TICKS_PER_FRAME {
            self.layout.tick();
        }
        true
    }

    fn aim_place(
        &mut self,
        place: MapPlace,
        selected: Option<&TerminalId>,
        now: Instant,
        reduce_motion: bool,
    ) -> bool {
        let Some(size) = self.place(place).measured_size() else {
            return false;
        };
        let Some(terminal) = selected else {
            return false;
        };
        let target = cluster_camera(&self.scene, terminal, size);
        self.place_mut(place)
            .aim(target, terminal, now, reduce_motion)
    }

    fn aim_full(
        &mut self,
        selected: Option<&TerminalId>,
        now: Instant,
        reduce_motion: bool,
    ) -> bool {
        if self.full.camera.is_some() {
            return self.aim_place(MapPlace::Full, selected, now, reduce_motion);
        }
        let Some(size) = self.full.measured_size() else {
            return false;
        };
        let fitted = everything_camera(&self.scene, size);
        self.full.camera = Some(fitted);
        self.full.follows = false;
        self.full.centred_for = selected.cloned();
        false
    }
}

impl WindowView {
    /// The agents the map draws: every terminal with an agent row, in list order, named as its row is.
    pub(super) fn agent_boxes(&self, drawn: &DrawnState) -> Vec<AgentBox> {
        let Some(arrangement) = &drawn.arrangement else {
            return Vec::new();
        };
        let mut boxes = Vec::new();
        for row in &arrangement.rows {
            let Some(agent_row) = drawn.agent_rows.get(&row.terminal) else {
                continue;
            };
            let directory = drawn.directories.get(&row.terminal);
            let folder = directory.map(String::as_str);
            let name = row_name(
                &row.title,
                true,
                folder,
                self.home.as_deref(),
                self.shown.settings.shell_row_name,
            );
            boxes.push(AgentBox {
                terminal: row.terminal.clone(),
                name,
                state: state_on_map(agent_row.state, agent_row.has_conversation),
                group: group_of(row, &arrangement.tab_groups),
            });
        }
        boxes
    }

    /// The graph and the rows that can show its records arrive separately.
    pub(super) fn update_map(&mut self, received: Option<AgentMap>) {
        let rows = &self.shown.drawn.agent_rows;
        let unlinked = rows.iter().filter(|(_, row)| row.session_id.is_none());
        let terminals = unlinked.map(|(terminal, _)| terminal);
        if let Some(map) = received {
            self.map.source = Rc::new(map);
        } else if terminals.clone().eq(self.map.status_only.iter()) {
            return;
        }
        self.map.status_only = terminals.cloned().collect();
        self.activity.map = visible_map(&self.map.source, &self.map.status_only);
        self.map.note_new_map();
    }

    /// Advances the map one frame; true while it still moves.
    pub(super) fn sync_map(
        &mut self,
        drawn: &DrawnState,
        now: Instant,
        reduce_motion: bool,
    ) -> bool {
        let boxes = self.agent_boxes(drawn);
        let settling = self.map.advance(&self.activity.map, boxes, reduce_motion);

        let selected = selected_terminal(drawn.arrangement.as_ref());
        if let Some(narrowed) = &self.map.narrowed
            && !narrowed_is_shown(narrowed, selected, &self.map.scene)
        {
            self.map.narrowed = None;
        }
        let pinned_gliding = self
            .map
            .aim_place(MapPlace::Pinned, selected, now, reduce_motion);
        let mut full_gliding = false;
        if self.map.full_open {
            full_gliding = self.map.aim_full(selected, now, reduce_motion);
        }
        settling || pinned_gliding || full_gliding
    }

    /// Runs the ticker that moves the marching lines while one moves on a drawn map, and stops it otherwise.
    pub(super) fn sync_flow(
        &mut self,
        drawn: &DrawnState,
        reduce_motion: bool,
        cx: &mut Context<Self>,
    ) {
        let selected = selected_terminal(drawn.arrangement.as_ref());
        let lines = &self.map.scene.lines;
        let moving = any_flows(
            lines,
            &self.activity.map,
            selected,
            self.map.narrowed.as_ref(),
        );
        let wanted = moving && self.map.drawn_last_frame() && !reduce_motion;
        if !wanted {
            self.flow_ticker = None;
            return;
        }
        if self.flow_ticker.is_some() {
            return;
        }
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FLOW_TICK).await;
                let stepped = this.update(cx, |view, cx| {
                    view.map.flow_steps = view.map.flow_steps.wrapping_add(1);
                    cx.notify();
                });
                if stepped.is_err() {
                    return;
                }
            }
        });
        self.flow_ticker = Some(ticker);
    }

    /// What a map is drawn from; none for the pinned map while no agent has a box.
    pub(super) fn map_input<'a>(
        &'a self,
        place: MapPlace,
        selected: Option<&'a TerminalId>,
        reduce_motion: bool,
    ) -> Option<MapInput<'a>> {
        let pinned_without_box = place == MapPlace::Pinned && self.map.scene.boxes.is_empty();
        if pinned_without_box {
            return None;
        }
        let drawing = self.map.place(place);
        let (scene, camera) = match drawing.camera {
            Some(camera) => (self.map.scene.clone(), camera),
            None => (Rc::new(UNMEASURED_SCENE), UNMEASURED_CAMERA),
        };
        let now_line = self.activity.log.board.now.as_deref();
        let mut flow_phase = 0.0;
        if !reduce_motion {
            let step_in_period = self.map.flow_steps % FLOW_STEPS;
            let period = FLOW_DASH + FLOW_GAP;
            let steps_per_period = FLOW_STEPS as f32;
            let per_step = period / steps_per_period;
            flow_phase = step_in_period as f32 * per_step;
        }
        Some(MapInput {
            place,
            scene,
            map: self.activity.map.clone(),
            camera,
            selected,
            narrowed: self.map.narrowed.as_ref(),
            now_line,
            recorded: drawing.recorded.clone(),
            look: &self.look,
            flow_phase,
        })
    }

    /// The subagent the log is narrowed to, as the map holds it.
    pub(super) fn narrowed_subagent(&self) -> Option<&MapSubagent> {
        let (terminal, id) = self.map.narrowed.as_ref()?;
        let agents = &self.activity.map.agents;
        let agent = agents.iter().find(|agent| agent.terminal == *terminal)?;
        agent.subagents.iter().find(|subagent| subagent.id == *id)
    }

    /// Shows the map in the middle, fitted to every agent once it is drawn.
    pub(crate) fn open_full_map(&mut self, cx: &mut Context<Self>) {
        self.map.full = PlaceState::new();
        self.map.full_open = true;
        cx.notify();
    }

    /// Puts the terminal back in the middle, with the keyboard.
    pub(crate) fn close_full_map(&mut self, cx: &mut Context<Self>) {
        if !self.map.full_open {
            return;
        }
        self.map.full_open = false;
        self.keyboard.terminal_wants_keyboard = true;
        cx.notify();
    }

    /// A press on the map, at a point inside it.
    pub(crate) fn map_pressed(&mut self, place: MapPlace, at: (f32, f32)) {
        let drawing = self.map.place_mut(place);
        let Some(camera) = drawing.camera else {
            return;
        };
        drawing.drag = Some(MapDrag {
            start: at,
            camera,
            moved: false,
        });
    }

    /// The pointer moved over the map; with the button held past a click's travel, the map moves with it.
    pub(crate) fn map_moved(
        &mut self,
        place: MapPlace,
        at: (f32, f32),
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        let drawing = self.map.place_mut(place);
        if !pressed {
            drawing.drag = None;
            return;
        }
        let Some(drag) = &mut drawing.drag else {
            return;
        };
        let dx = at.0 - drag.start.0;
        let dy = at.1 - drag.start.1;
        let travel = dx.abs() + dy.abs();
        if !drag.moved && travel < CLICK_TRAVEL {
            return;
        }
        drag.moved = true;
        let moved = drag.camera.moved_by(dx, dy);
        drawing.taken_by_hand(moved);
        cx.notify();
    }

    /// The press on the map ended.
    pub(crate) fn map_released(&mut self, place: MapPlace) {
        self.map.place_mut(place).drag = None;
    }

    /// Whether the press under way has moved the map, so its release is not a click.
    pub(crate) fn map_was_dragged(&self, place: MapPlace) -> bool {
        let drag = &self.map.place(place).drag;
        drag.as_ref().is_some_and(|drag| drag.moved)
    }

    /// Zooms the map by `factor` about a point inside it, or about its middle.
    pub(crate) fn map_zoom(
        &mut self,
        place: MapPlace,
        factor: f32,
        about: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let drawing = self.map.place_mut(place);
        let Some(camera) = drawing.camera else {
            return;
        };
        let centre = match about {
            Some(point) => point,
            None => {
                let Some(size) = drawing.measured_size() else {
                    return;
                };
                (size.0 / 2.0, size.1 / 2.0)
            }
        };
        let zoomed = camera.zoomed_about(centre, factor);
        drawing.taken_by_hand(zoomed);
        cx.notify();
    }

    /// Fits every agent into the map.
    pub(crate) fn map_fit(&mut self, place: MapPlace, cx: &mut Context<Self>) {
        let Some(size) = self.map.place(place).measured_size() else {
            return;
        };
        let fitted = everything_camera(&self.map.scene, size);
        self.map.place_mut(place).taken_by_hand(fitted);
        cx.notify();
    }

    /// Shows the map through this camera.
    pub(crate) fn map_show(&mut self, place: MapPlace, camera: Camera, cx: &mut Context<Self>) {
        self.map.place_mut(place).taken_by_hand(camera);
        cx.notify();
    }

    /// Puts what arrived since the last frame into the scene, for an answer given between frames.
    pub(super) fn catch_up_map(&mut self) {
        let drawn = self.drawn();
        let boxes = self.agent_boxes(&drawn);
        let map = self.activity.map.clone();
        self.map.catch_up(&map, boxes);
    }

    pub(super) fn map_scene(&self) -> Rc<Scene> {
        self.map.scene.clone()
    }

    pub(super) fn map_at_rest(&self) -> bool {
        self.map.layout.at_rest()
    }

    pub(super) fn map_viewed(&self, place: MapPlace) -> Option<Viewed> {
        let drawing = self.map.place(place);
        let camera = drawing.camera?;
        let size = drawing.measured_size()?;
        let mut looked_at = LookPlace::Pinned;
        if place == MapPlace::Full {
            looked_at = LookPlace::Full;
        }
        Some(Viewed {
            place: looked_at,
            camera,
            size,
        })
    }

    /// Records whether the pointer is over a map; the layout holds still while it is.
    pub(crate) fn map_hovered(&mut self, place: MapPlace, hovered: bool, cx: &mut Context<Self>) {
        self.map.place_mut(place).hovered = hovered;
        cx.notify();
    }

    /// Narrows the log to a subagent, or clears the narrowing when it is already that one.
    pub(crate) fn narrow_to(&mut self, terminal: &TerminalId, id: &str, cx: &mut Context<Self>) {
        let picked = (terminal.clone(), id.to_string());
        if self.map.narrowed.as_ref() == Some(&picked) {
            self.map.narrowed = None;
        } else {
            self.map.narrowed = Some(picked);
            self.select(terminal, cx);
        }
        cx.notify();
    }

    /// Clears the narrowing: the log shows everything again.
    pub(crate) fn show_everything(&mut self, cx: &mut Context<Self>) {
        self.map.narrowed = None;
        cx.notify();
    }
}

/// An agent's state as the map marks it: one that has finished keeps its done mark after it has been seen.
fn state_on_map(state: RowState, has_conversation: bool) -> RowState {
    let finished = state == RowState::Idle && has_conversation;
    if finished {
        return RowState::Done;
    }
    state
}

fn group_of(row: &Row, tab_groups: &[TabGroup]) -> Option<BoxGroup> {
    let id = row.tab_group.as_ref()?;
    let place = tab_groups.iter().position(|group| group.id == *id)?;
    Some(BoxGroup {
        id: id.clone(),
        name: tab_groups[place].name.clone(),
        place,
    })
}

fn narrowed_is_shown(
    narrowed: &(TerminalId, String),
    selected: Option<&TerminalId>,
    scene: &Scene,
) -> bool {
    let (terminal, id) = narrowed;
    if selected != Some(terminal) {
        return false;
    }
    scene
        .dots
        .iter()
        .any(|dot| dot.terminal == *terminal && dot.id == *id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_map::scene::SceneDot;
    use taco_protocol::MapAgent;

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    #[test]
    fn an_agent_that_has_finished_keeps_its_done_mark_on_the_map() {
        let cases = [
            (RowState::Idle, true, RowState::Done),
            (RowState::Idle, false, RowState::Idle),
            (RowState::Done, true, RowState::Done),
            (RowState::Working, true, RowState::Working),
            (RowState::Needs, true, RowState::Needs),
        ];
        for (state, has_conversation, marked) in cases {
            assert_eq!(state_on_map(state, has_conversation), marked);
        }
    }

    #[test]
    fn a_rows_group_is_its_tab_group_by_its_place_in_the_list() {
        let tab_group = |id: &str, name: &str| TabGroup {
            id: taco_protocol::TabGroupId(id.to_string()),
            name: name.to_string(),
            collapsed: false,
        };
        let listed = [tab_group("g1", "billing"), tab_group("g2", "docs")];
        let row_in = |id: Option<&str>| Row {
            terminal: terminal("t1"),
            title: "claude".to_string(),
            tab_group: id.map(|id| taco_protocol::TabGroupId(id.to_string())),
        };

        let second = group_of(&row_in(Some("g2")), &listed).unwrap();
        assert_eq!(second.id, taco_protocol::TabGroupId("g2".to_string()));
        assert_eq!(second.name, "docs");
        assert_eq!(second.place, 1);

        assert_eq!(group_of(&row_in(None), &listed), None);
        assert_eq!(group_of(&row_in(Some("gone")), &listed), None);
    }

    fn dot(name: &str, id: &str) -> SceneDot {
        SceneDot {
            terminal: terminal(name),
            id: id.to_string(),
            x: 0.0,
            y: 0.0,
            running: false,
            label: "subagent".to_string(),
            label_on_left: false,
            alpha: 1.0,
        }
    }

    fn camera_at(offset_x: f32) -> Camera {
        Camera {
            zoom: 1.0,
            offset_x,
            offset_y: 0.0,
        }
    }

    fn map_with(subagents: usize) -> AgentMap {
        let mut held = Vec::new();
        for index in 0..subagents {
            held.push(MapSubagent {
                id: format!("s{index}"),
                parent: None,
                description: None,
                brief: None,
                kind: None,
                batch: 0,
                running: false,
                steps: 0,
                recent_steps: Vec::new(),
                report: None,
                started_ms: 0,
                stopped_ms: None,
                finished_tick: None,
            });
        }
        AgentMap {
            agents: vec![MapAgent {
                terminal: terminal("t1"),
                subagents: held,
            }],
            talks: Vec::new(),
            ..AgentMap::default()
        }
    }

    fn positions(state: &MapState) -> Vec<(BodyKey, f32, f32)> {
        let bodies = state.layout.bodies();
        bodies
            .map(|(key, body)| (key.clone(), body.x, body.y))
            .collect()
    }

    #[test]
    fn a_status_only_box_has_no_subagents_or_talks_from_its_previous_session() {
        use taco_protocol::MapTalk;

        let mut received = map_with(2);
        for (from, to) in [("t1", "t2"), ("t2", "t1"), ("t2", "t3")] {
            let peer = terminal(to);
            received.talks.push(MapTalk {
                terminal: terminal(from),
                peer: MapPeer::Terminal(peer),
                messages: Vec::new(),
            });
        }
        let stored = Rc::new(received);
        let hidden = [terminal("t1")].into();
        let visible = visible_map(&stored, &hidden);
        assert_eq!(visible.talks, stored.talks[2..]);
        assert!(visible.agents.is_empty());
        let boxes = vec![AgentBox {
            terminal: terminal("t1"),
            name: "Review".into(),
            state: RowState::Needs,
            group: None,
        }];
        let mut state = MapState::new();
        state.catch_up(&visible, boxes);
        assert_eq!(state.scene.boxes.len(), 1);
        assert_eq!(state.scene.boxes[0].state, Some(RowState::Needs));
        assert!(state.scene.dots.is_empty());
        assert!(state.scene.lines.is_empty());
        assert_eq!(stored.agents[0].subagents.len(), 2);
        assert_eq!(stored.talks.len(), 3);
    }

    #[test]
    fn a_narrowing_stays_only_while_its_subagent_is_in_the_watched_terminals_map() {
        let scene = Scene {
            dots: vec![dot("t1", "s1"), dot("t2", "s9"), dot("t2", "s1")],
            ..Scene::default()
        };
        let watched = terminal("t1");
        let shown = (terminal("t1"), "s1".to_string());
        assert!(narrowed_is_shown(&shown, Some(&watched), &scene));

        let another_terminals = (terminal("t2"), "s9".to_string());
        assert!(!narrowed_is_shown(
            &another_terminals,
            Some(&watched),
            &scene
        ));

        let gone = (terminal("t1"), "s2".to_string());
        assert!(!narrowed_is_shown(&gone, Some(&watched), &scene));

        let other_watched = terminal("t2");
        assert!(!narrowed_is_shown(&shown, Some(&other_watched), &scene));
        let same_id_there = (terminal("t2"), "s1".to_string());
        assert!(narrowed_is_shown(
            &same_id_there,
            Some(&other_watched),
            &scene
        ));
    }

    #[test]
    fn the_camera_follows_until_it_is_taken_and_again_after_another_selection() {
        let mut place = PlaceState::new();
        let now = Instant::now();
        let first = terminal("t1");
        let second = terminal("t2");
        let target = camera_at(10.0);
        place.aim(Some(target), &first, now, false);
        assert!(place.follows);
        assert_eq!(place.camera, Some(target));

        let by_hand = camera_at(40.0);
        place.taken_by_hand(by_hand);
        assert!(!place.follows);
        place.aim(Some(target), &first, now, false);
        assert!(!place.follows);
        assert_eq!(place.camera, Some(by_hand));

        let elsewhere = camera_at(90.0);
        let gliding = place.aim(Some(elsewhere), &second, now, false);
        assert!(place.follows);
        assert!(gliding);
        assert!(place.glide.is_some());

        place.aim(Some(target), &first, now, false);
        place.taken_by_hand(by_hand);
        place.aim(None, &terminal("plain"), now, false);
        place.aim(Some(target), &first, now, false);
        assert!(place.follows);
    }

    #[test]
    fn the_first_map_opens_at_rest_and_a_later_change_waits_while_the_pointer_is_on_a_map() {
        let boxes = vec![AgentBox {
            terminal: terminal("t1"),
            name: "t1".to_string(),
            state: RowState::Idle,
            group: None,
        }];
        let mut state = MapState::new();
        let first = map_with(3);
        state.note_new_map();
        state.pinned.recorded.drawn.set(true);
        state.advance(&first, boxes.clone(), false);
        assert!(state.layout.at_rest());

        let later = map_with(4);
        state.note_new_map();
        state.pinned.recorded.drawn.set(true);
        let moving = state.advance(&later, boxes.clone(), false);
        assert!(moving);
        assert!(!state.layout.at_rest());

        state.pinned.hovered = true;
        state.pinned.recorded.drawn.set(true);
        let held = positions(&state);
        let moving = state.advance(&later, boxes.clone(), false);
        assert!(!moving);
        let still = positions(&state);
        assert_eq!(still, held);

        state.full.recorded.drawn.set(true);
        state.advance(&later, boxes, false);
        assert!(!state.pinned.hovered);
        let released = positions(&state);
        assert_ne!(released, held);
    }

    #[test]
    fn a_map_that_arrived_since_the_last_frame_is_in_the_scene_and_still_opens_at_rest() {
        let boxes = vec![AgentBox {
            terminal: terminal("t1"),
            name: "t1".to_string(),
            state: RowState::Idle,
            group: None,
        }];
        let mut state = MapState::new();
        let arrived = map_with(3);
        state.note_new_map();

        state.catch_up(&arrived, boxes.clone());
        assert_eq!(state.scene.boxes.len(), 1);
        assert_eq!(state.scene.dots.len(), 3);
        assert!(!state.layout.at_rest());

        state.pinned.recorded.drawn.set(true);
        state.advance(&arrived, boxes, false);
        assert!(state.layout.at_rest());
    }
}
