use super::super::bodies::{Bodies, GROUP_GAP, bodies_for};
use super::super::geometry::{
    ARC_GAP, MAX_ARC_STEP, box_corners, convex_hull, gap_between, is_inside, nearest_on_outline,
    segments_cross,
};
use super::super::groups::GROUP_PADDING;
use super::*;
use taco_protocol::{MapAgent, MapMessage, MapSubagent, MapTalk};

fn terminal(name: &str) -> TerminalId {
    TerminalId(name.to_string())
}

fn agent_box(name: &str) -> AgentBox {
    AgentBox {
        terminal: terminal(name),
        linked: true,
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
        finished_tick: None,
    }
}

fn talk(from: &str, peer: MapPeer, messages: usize) -> MapTalk {
    let message = MapMessage {
        at_ms: 0,
        from_terminal: true,
        text: "hi".to_string(),
        summary: None,
        terminal_tick: None,
        peer_tick: None,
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
        ..AgentMap::default()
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
        ..AgentMap::default()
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
        ..AgentMap::default()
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
        0,
        hub,
        (-100.0, 0.0),
        MIN_ARC_RADIUS,
    );
    let right = arc_dots(
        &terminal("t1"),
        &members,
        0,
        hub,
        (100.0, 0.0),
        MIN_ARC_RADIUS,
    );
    assert!(left[0].label_on_left);
    assert!(!right[0].label_on_left);

    let map = AgentMap {
        agents: vec![MapAgent {
            terminal: terminal("t1"),
            subagents: vec![sub("top", None, 0), sub("nested", Some("top"), 1)],
        }],
        talks: Vec::new(),
        ..AgentMap::default()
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
        ..AgentMap::default()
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
        ..AgentMap::default()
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
        ..AgentMap::default()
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
    let map = AgentMap {
        agents,
        talks,
        ..AgentMap::default()
    };
    (map, boxes)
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
        linked: true,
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
                ..AgentMap::default()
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
        ..AgentMap::default()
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
        terminal_tick: None,
        peer_tick: None,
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
        ..AgentMap::default()
    };
    let scene = settled(&map, &[agent_box("t1"), agent_box("t2")]);
    assert_eq!(scene.badges[0].digest, "Rebased onto main, thanks");
}

fn finished_at(id: &str, tick: u64) -> MapSubagent {
    let mut finished = sub(id, None, 0);
    finished.finished_tick = Some(tick);
    finished
}

fn stamped_talk(from: &str, messages: usize) -> MapTalk {
    let mut stamped = talk(from, MapPeer::Outside("x".to_string()), messages);
    for message in &mut stamped.messages {
        message.terminal_tick = Some(0);
    }
    stamped
}

#[test]
fn a_line_is_drawn_as_dark_as_it_is_strong() {
    let mut running = sub("run", None, 0);
    running.running = true;
    let agent = MapAgent {
        terminal: terminal("t1"),
        subagents: vec![running, finished_at("old", 0)],
    };
    let mut map = AgentMap {
        agents: vec![agent],
        talks: vec![stamped_talk("t1", 3), stamped_talk("t1", 1)],
        ..AgentMap::default()
    };
    map.ticks.insert(terminal("t1"), 0);
    let fresh_scene = settled(&map, &[agent_box("t1")]);
    map.ticks.insert(terminal("t1"), 2);
    let aged_scene = settled(&map, &[agent_box("t1")]);

    let dot_alpha = |scene: &Scene, id: &str| dots_named(scene, id)[0].alpha;
    let line_alpha = |scene: &Scene, id: &str| {
        let line = scene.lines.iter().find(|line| match &line.link {
            Link::Subagent { id: own, .. } => own == id,
            Link::Talk(_) => false,
        });
        line.unwrap().alpha
    };
    assert_eq!(dot_alpha(&aged_scene, "run"), 1.0);
    assert_eq!(line_alpha(&aged_scene, "run"), 1.0);
    assert!(dot_alpha(&aged_scene, "old") < dot_alpha(&fresh_scene, "old"));
    assert!(line_alpha(&aged_scene, "old") < line_alpha(&fresh_scene, "old"));

    assert_eq!(fresh_scene.badges[0].alpha, 1.0);
    assert!(fresh_scene.badges[1].alpha < 1.0);
    assert_eq!(
        alpha_of(GONE_AT, 1.0),
        0.0,
        "nothing left to see as it goes"
    );
}
