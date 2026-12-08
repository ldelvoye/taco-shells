use taco_protocol::{
    AgentMap, LookBox, LookDot, LookPlace, LookTalk, LookView, MapLook, TerminalId,
};

use super::camera::{Camera, LABEL_ZOOM};
use super::pills::pill_reads;
use super::scene::{
    BOX_HEIGHT, BoxKey, DOT_SIZE, Scene, SceneBadge, SceneBox, SceneDot, talk_ends,
};

const AGENT_PREFIX: &str = "agent:";
const OUTSIDE_PREFIX: &str = "outside:";
const DOT_PREFIX: &str = "sub:";
const TALK_PREFIX: &str = "talk:";
const TENTHS: f32 = 10.0;
const THOUSANDTHS: f32 = 1000.0;

/// One map on screen, as the window holds it.
pub(crate) struct Viewed {
    pub(crate) place: LookPlace,
    pub(crate) camera: Camera,
    pub(crate) size: (f32, f32),
}

/// What an id from a look names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    Box(BoxKey),
    Dot { terminal: TerminalId, id: String },
    Talk(usize),
}

/// What the map draws, as an agent is told it.
pub(crate) fn look_of(
    scene: &Scene,
    map: &AgentMap,
    viewed: Option<&Viewed>,
    settled: bool,
    you: Option<&TerminalId>,
) -> MapLook {
    let boxes = scene.boxes.iter().map(|one| look_box(one, viewed));
    let dots = scene.dots.iter().map(|dot| look_dot(dot, viewed));
    let talks = scene
        .badges
        .iter()
        .filter_map(|badge| look_talk(badge, scene, map, viewed));
    MapLook {
        you: you_of(scene, you),
        view: viewed.map(look_view),
        settled,
        boxes: boxes.collect(),
        dots: dots.collect(),
        talks: talks.collect(),
    }
}

/// The target an id from a look names; none for anything else.
pub(crate) fn target_of(id: &str) -> Option<Target> {
    if let Some(name) = id.strip_prefix(AGENT_PREFIX) {
        if name.is_empty() {
            return None;
        }
        let terminal = TerminalId(name.to_string());
        return Some(Target::Box(BoxKey::Agent(terminal)));
    }
    if let Some(label) = id.strip_prefix(OUTSIDE_PREFIX) {
        if label.is_empty() {
            return None;
        }
        return Some(Target::Box(BoxKey::Outside(label.to_string())));
    }
    if let Some(rest) = id.strip_prefix(DOT_PREFIX) {
        let (terminal, subagent) = rest.split_once('/')?;
        if terminal.is_empty() || subagent.is_empty() {
            return None;
        }
        return Some(Target::Dot {
            terminal: TerminalId(terminal.to_string()),
            id: subagent.to_string(),
        });
    }
    let number = id.strip_prefix(TALK_PREFIX)?;
    let index = number.parse().ok()?;
    Some(Target::Talk(index))
}

/// The middle of a target in the map's own coordinates; none when the scene does not draw it.
pub(crate) fn place_of(target: &Target, scene: &Scene) -> Option<(f32, f32)> {
    match target {
        Target::Box(key) => {
            let one = scene.boxes.iter().find(|one| one.key == *key)?;
            Some((one.x, one.y))
        }
        Target::Dot { terminal, id } => {
            let mut dots = scene.dots.iter();
            let dot = dots.find(|dot| dot.terminal == *terminal && dot.id == *id)?;
            Some((dot.x, dot.y))
        }
        Target::Talk(index) => {
            let badge = scene.badges.iter().find(|badge| badge.talk == *index)?;
            Some((badge.x, badge.y))
        }
    }
}

fn rounded(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

fn box_id(key: &BoxKey) -> String {
    match key {
        BoxKey::Agent(terminal) => format!("{AGENT_PREFIX}{}", terminal.0),
        BoxKey::Outside(label) => format!("{OUTSIDE_PREFIX}{label}"),
    }
}

fn dot_id(dot: &SceneDot) -> String {
    format!("{DOT_PREFIX}{}/{}", dot.terminal.0, dot.id)
}

fn you_of(scene: &Scene, you: Option<&TerminalId>) -> Option<String> {
    let terminal = you?;
    let key = BoxKey::Agent(terminal.clone());
    let own = scene.boxes.iter().find(|one| one.key == key)?;
    Some(box_id(&own.key))
}

fn look_view(viewed: &Viewed) -> LookView {
    LookView {
        place: viewed.place,
        width: rounded(viewed.size.0, TENTHS),
        height: rounded(viewed.size.1, TENTHS),
        zoom: rounded(viewed.camera.zoom, THOUSANDTHS),
        offset_x: rounded(viewed.camera.offset_x, TENTHS),
        offset_y: rounded(viewed.camera.offset_y, TENTHS),
    }
}

fn on_screen(viewed: Option<&Viewed>, centre: (f32, f32), half: (f32, f32)) -> bool {
    let Some(viewed) = viewed else {
        return false;
    };
    let zoom = viewed.camera.zoom;
    let (x, y) = viewed.camera.to_screen(centre);
    let reach = (half.0 * zoom, half.1 * zoom);
    let (width, height) = viewed.size;
    x - reach.0 <= width && x + reach.0 >= 0.0 && y - reach.1 <= height && y + reach.1 >= 0.0
}

fn look_box(one: &SceneBox, viewed: Option<&Viewed>) -> LookBox {
    let half = (one.width / 2.0, BOX_HEIGHT / 2.0);
    let outside = matches!(one.key, BoxKey::Outside(_));
    LookBox {
        id: box_id(&one.key),
        name: one.name.clone(),
        outside,
        state: one.state,
        group: one.group.clone(),
        x: rounded(one.x, TENTHS),
        y: rounded(one.y, TENTHS),
        width: rounded(one.width, TENTHS),
        height: BOX_HEIGHT,
        in_view: on_screen(viewed, (one.x, one.y), half),
    }
}

fn look_dot(dot: &SceneDot, viewed: Option<&Viewed>) -> LookDot {
    let half = (DOT_SIZE / 2.0, DOT_SIZE / 2.0);
    let mut label_shown = false;
    if let Some(viewed) = viewed {
        label_shown = viewed.camera.zoom >= LABEL_ZOOM;
    }
    let agent = BoxKey::Agent(dot.terminal.clone());
    LookDot {
        id: dot_id(dot),
        agent: box_id(&agent),
        label: dot.label.clone(),
        running: dot.running,
        x: rounded(dot.x, TENTHS),
        y: rounded(dot.y, TENTHS),
        label_shown,
        in_view: on_screen(viewed, (dot.x, dot.y), half),
    }
}

fn look_talk(
    badge: &SceneBadge,
    scene: &Scene,
    map: &AgentMap,
    viewed: Option<&Viewed>,
) -> Option<LookTalk> {
    let talk = map.talks.get(badge.talk)?;
    let (own, peer) = talk_ends(talk);
    let mut pill = badge.digest.clone();
    if let Some(viewed) = viewed
        && !pill_reads(badge, scene, viewed.camera)
    {
        pill = badge.count.to_string();
    }
    Some(LookTalk {
        id: format!("{TALK_PREFIX}{}", badge.talk),
        between: [box_id(&own), box_id(&peer)],
        messages: badge.count,
        pill,
        x: rounded(badge.x, TENTHS),
        y: rounded(badge.y, TENTHS),
        in_view: on_screen(viewed, (badge.x, badge.y), (0.0, 0.0)),
    })
}

#[cfg(test)]
mod tests {
    use taco_protocol::{MapPeer, MapTalk};

    use super::*;
    use crate::agent_map::scene::box_width;

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn scene_box(key: BoxKey, x: f32, group: Option<&str>) -> SceneBox {
        SceneBox {
            key,
            x,
            y: 0.0,
            name: "name".to_string(),
            state: None,
            width: box_width("name"),
            group: group.map(str::to_string),
        }
    }

    fn scene_dot(id: &str, y: f32) -> SceneDot {
        SceneDot {
            terminal: terminal("t1"),
            id: id.to_string(),
            x: 0.0,
            y,
            running: true,
            label: "label".to_string(),
            label_on_left: false,
            alpha: 1.0,
        }
    }

    fn viewed(zoom: f32) -> Viewed {
        Viewed {
            place: LookPlace::Pinned,
            camera: Camera {
                zoom,
                offset_x: 100.0,
                offset_y: 100.0,
            },
            size: (400.0, 300.0),
        }
    }

    #[test]
    fn a_look_names_what_is_drawn_and_what_is_in_view() {
        let scene = Scene {
            boxes: vec![
                scene_box(BoxKey::Agent(terminal("t1")), 0.0, None),
                scene_box(BoxKey::Agent(terminal("t2")), 100.0, Some("billing")),
                scene_box(BoxKey::Outside("far".to_string()), 5000.0, None),
            ],
            dots: vec![scene_dot("a", 60.0), scene_dot("b", 70.0)],
            badges: vec![SceneBadge {
                x: 50.0,
                y: 120.0,
                count: 3,
                digest: "hello there".to_string(),
                talk: 0,
                alpha: 1.0,
            }],
            ..Scene::default()
        };
        let map = AgentMap {
            agents: Vec::new(),
            talks: vec![MapTalk {
                terminal: terminal("t1"),
                peer: MapPeer::Terminal(terminal("t2")),
                messages: Vec::new(),
            }],
            ..AgentMap::default()
        };

        let at_one = viewed(1.0);
        let look = look_of(&scene, &map, Some(&at_one), true, Some(&terminal("t1")));
        let box_ids: Vec<&str> = look.boxes.iter().map(|one| one.id.as_str()).collect();
        assert_eq!(box_ids, ["agent:t1", "agent:t2", "outside:far"]);
        let in_view: Vec<bool> = look.boxes.iter().map(|one| one.in_view).collect();
        assert_eq!(in_view, [true, true, false]);
        assert!(look.boxes[2].outside);
        let groups: Vec<Option<&str>> = look.boxes.iter().map(|one| one.group.as_deref()).collect();
        assert_eq!(groups, [None, Some("billing"), None]);
        let dot_ids: Vec<&str> = look.dots.iter().map(|dot| dot.id.as_str()).collect();
        assert_eq!(dot_ids, ["sub:t1/a", "sub:t1/b"]);
        assert_eq!(look.dots[0].agent, "agent:t1");
        assert_eq!(look.talks[0].id, "talk:0");
        assert_eq!(look.talks[0].between, ["agent:t1", "agent:t2"]);
        assert_eq!(look.you.as_deref(), Some("agent:t1"));

        assert_eq!(look.talks[0].pill, "hello there");
        assert!(!look.dots[0].label_shown);
        let zoomed_out = viewed(0.4);
        let far = look_of(&scene, &map, Some(&zoomed_out), true, None);
        assert_eq!(far.talks[0].pill, "3");
        let zoomed_in = viewed(1.5);
        let near = look_of(&scene, &map, Some(&zoomed_in), true, None);
        assert!(near.dots[0].label_shown);

        let stranger = look_of(&scene, &map, Some(&at_one), true, Some(&terminal("t9")));
        assert_eq!(stranger.you, None);

        let blind = look_of(&scene, &map, None, false, None);
        assert!(blind.view.is_none());
        assert!(!blind.settled);
        let seen = blind.boxes.iter().any(|one| one.in_view)
            || blind.dots.iter().any(|dot| dot.in_view)
            || blind.talks.iter().any(|talk| talk.in_view);
        assert!(!seen);
        assert_eq!(blind.talks[0].pill, "hello there");
    }

    #[test]
    fn an_id_names_its_target_and_anything_else_names_nothing() {
        let agent = Target::Box(BoxKey::Agent(terminal("t1")));
        assert_eq!(target_of("agent:t1"), Some(agent));
        let outside = Target::Box(BoxKey::Outside("far".to_string()));
        assert_eq!(target_of("outside:far"), Some(outside));
        let dot = Target::Dot {
            terminal: terminal("t1"),
            id: "a".to_string(),
        };
        assert_eq!(target_of("sub:t1/a"), Some(dot));
        let nested = Target::Dot {
            terminal: terminal("t1"),
            id: "a/b".to_string(),
        };
        assert_eq!(target_of("sub:t1/a/b"), Some(nested));
        assert_eq!(target_of("talk:2"), Some(Target::Talk(2)));

        for malformed in ["", "agent:", "talk:x", "dot:1"] {
            assert_eq!(target_of(malformed), None, "{malformed:?}");
        }
    }
}
