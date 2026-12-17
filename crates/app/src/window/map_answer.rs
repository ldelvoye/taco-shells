use std::time::Instant;

use gpui::Context;
use taco_host::MapAsked;
use taco_protocol::{
    MapAgent, MapAnswer, MapAsk, MapHover, MapLook, MapSubagent, MapTalk, TerminalId,
};
use taco_rules::selected_terminal;

use super::{MapPlace, WindowView};
use crate::agent_map::camera::{Camera, LABEL_ZOOM};
use crate::agent_map::look::{Target, Viewed, look_of, place_of, target_of};
use crate::agent_map::scene::{BoxKey, Scene};
use crate::agent_map::view::{badge_tip, box_tip, cluster_camera, cut, dot_tip, everything_camera};

const NOT_ON_SCREEN: &str =
    "No map is on screen. Open the full view with the full action, then look again.";
const BAD_FACTOR: &str = "zoom needs a factor above 0.";
const BAD_MOVE: &str = "move needs dx and dy as plain numbers.";
const RECORD_CHARACTERS: usize = 2_000;
const RECORD_MESSAGES: usize = 30;

/// What an ask does to the user's view.
#[derive(Debug, PartialEq)]
enum ViewChange {
    Nothing,
    Show(Camera),
    OpenFull,
    CloseFull,
}

impl WindowView {
    /// Answers an agent's ask about the map, moving the user's view when the ask says to.
    pub(super) fn map_asked(&mut self, asked: MapAsked, cx: &mut Context<Self>) {
        // The agent has been told nothing was done, so nothing may be.
        if Instant::now() >= asked.answer_by {
            return;
        }
        let answer = self.answer_map(asked.you, asked.ask, cx);
        let _ = asked.reply.send(answer);
    }

    fn answer_map(
        &mut self,
        you: Option<TerminalId>,
        ask: MapAsk,
        cx: &mut Context<Self>,
    ) -> MapAnswer {
        // Answered whether or not a map is drawn.
        if ask == MapAsk::PictureRoom {
            let room = self.picture_room_now();
            return MapAnswer::PictureRoom(room);
        }
        self.catch_up_map();
        if let MapAsk::Hover { target } = &ask {
            return self.hover_for_agent(target);
        }

        let place = self.map_place_acted_on();
        let scene = self.map_scene();
        let viewed = self.map_viewed(place);
        let change = view_change(&ask, &scene, viewed.as_ref(), self.map.full_open);
        match change {
            Err(reason) => return MapAnswer::Refused(reason),
            Ok(ViewChange::Nothing) => {}
            Ok(ViewChange::Show(camera)) => self.map_show(place, camera, cx),
            Ok(ViewChange::OpenFull) => self.open_full_map(cx),
            Ok(ViewChange::CloseFull) => self.close_full_map(cx),
        }
        let shown_place = self.map_place_acted_on();
        let look = self.look_at(shown_place, you.as_ref());
        MapAnswer::Look(look)
    }

    fn map_place_acted_on(&self) -> MapPlace {
        if self.map.full_open {
            return MapPlace::Full;
        }
        MapPlace::Pinned
    }

    fn look_at(&self, place: MapPlace, you: Option<&TerminalId>) -> MapLook {
        let scene = self.map_scene();
        let map = self.activity.map.clone();
        let viewed = self.map_viewed(place);
        let settled = self.map_at_rest();
        look_of(&scene, &map, viewed.as_ref(), settled, you)
    }

    fn hover_for_agent(&self, id: &str) -> MapAnswer {
        let scene = self.map_scene();
        let map = self.activity.map.clone();
        let Some(target) = target_of(id) else {
            return unknown_target(id);
        };
        let hover = match &target {
            Target::Box(key) => {
                let found = scene.boxes.iter().find(|one| one.key == *key);
                let Some(one) = found else {
                    return unknown_target(id);
                };
                let now_line = self.now_line_for(key);
                let tip = box_tip(one, &scene, now_line);
                MapHover {
                    tip: tip.text_lines(),
                    subagent: None,
                    talk: None,
                }
            }
            Target::Dot { terminal, id: sub } => {
                let mut dots = scene.dots.iter();
                let found = dots.find(|dot| dot.terminal == *terminal && dot.id == *sub);
                let Some(dot) = found else {
                    return unknown_target(id);
                };
                let tip = dot_tip(dot, &map);
                let record = subagent_record(&map.agents, terminal, sub);
                MapHover {
                    tip: tip.text_lines(),
                    subagent: record,
                    talk: None,
                }
            }
            Target::Talk(index) => {
                if !scene.badges.iter().any(|badge| badge.talk == *index) {
                    return unknown_target(id);
                }
                let Some(talk) = map.talks.get(*index) else {
                    return unknown_target(id);
                };
                let tip = badge_tip(talk, &scene);
                MapHover {
                    tip: tip.text_lines(),
                    subagent: None,
                    talk: Some(talk_record(talk)),
                }
            }
        };
        MapAnswer::Hover(hover)
    }

    fn now_line_for(&self, key: &BoxKey) -> Option<&str> {
        let BoxKey::Agent(terminal) = key else {
            return None;
        };
        let drawn = self.drawn();
        let selected = selected_terminal(drawn.arrangement.as_ref());
        if selected != Some(terminal)
            || !super::activity_state::can_watch(terminal, &drawn.agent_rows)
        {
            return None;
        }
        self.activity.log.board.now.as_deref()
    }
}

fn unknown_text(id: &str) -> String {
    format!("Nothing on the map has the id {id}. Look for the ids.")
}

fn unknown_target(id: &str) -> MapAnswer {
    let text = unknown_text(id);
    MapAnswer::Refused(text)
}

fn view_change(
    ask: &MapAsk,
    scene: &Scene,
    viewed: Option<&Viewed>,
    full_open: bool,
) -> Result<ViewChange, String> {
    match ask {
        MapAsk::Look | MapAsk::Hover { .. } | MapAsk::PictureRoom => Ok(ViewChange::Nothing),
        MapAsk::Full { open: false } => Ok(ViewChange::CloseFull),
        // Opening it again would fit it afresh and lose where the user had moved it.
        MapAsk::Full { open: true } if full_open => Ok(ViewChange::Nothing),
        MapAsk::Full { open: true } => Ok(ViewChange::OpenFull),
        MapAsk::Zoom { factor } => {
            if !factor.is_finite() || *factor <= 0.0 {
                return Err(BAD_FACTOR.to_string());
            }
            let viewed = viewed.ok_or(NOT_ON_SCREEN)?;
            let middle = (viewed.size.0 / 2.0, viewed.size.1 / 2.0);
            let zoomed = viewed.camera.zoomed_about(middle, *factor);
            Ok(ViewChange::Show(zoomed))
        }
        MapAsk::Move { dx, dy } => {
            if !dx.is_finite() || !dy.is_finite() {
                return Err(BAD_MOVE.to_string());
            }
            let viewed = viewed.ok_or(NOT_ON_SCREEN)?;
            let moved = viewed.camera.moved_by(*dx, *dy);
            Ok(ViewChange::Show(moved))
        }
        MapAsk::Focus { target: id } => {
            let target = target_of(id).ok_or_else(|| unknown_text(id))?;
            let point = place_of(&target, scene).ok_or_else(|| unknown_text(id))?;
            let viewed = viewed.ok_or(NOT_ON_SCREEN)?;
            let focused = focus_camera(&target, point, scene, viewed);
            Ok(ViewChange::Show(focused))
        }
        MapAsk::Fit => {
            let viewed = viewed.ok_or(NOT_ON_SCREEN)?;
            let fitted = everything_camera(scene, viewed.size);
            Ok(ViewChange::Show(fitted))
        }
    }
}

fn focus_camera(target: &Target, point: (f32, f32), scene: &Scene, viewed: &Viewed) -> Camera {
    if let Target::Box(BoxKey::Agent(terminal)) = target
        && let Some(cluster) = cluster_camera(scene, terminal, viewed.size)
    {
        return cluster;
    }
    let mut zoom = viewed.camera.zoom;
    // A dot's label is drawn only from this zoom up.
    let is_dot = matches!(target, Target::Dot { .. });
    if is_dot && zoom < LABEL_ZOOM {
        zoom = LABEL_ZOOM;
    }
    Camera::centred_on(point, zoom, viewed.size)
}

fn cut_record(text: Option<&str>) -> Option<String> {
    let text = text?;
    Some(cut(text, RECORD_CHARACTERS))
}

fn subagent_record(agents: &[MapAgent], terminal: &TerminalId, id: &str) -> Option<MapSubagent> {
    let agent = agents.iter().find(|agent| agent.terminal == *terminal)?;
    let found = agent.subagents.iter().find(|subagent| subagent.id == id)?;
    let mut record = found.clone();
    record.brief = cut_record(found.brief.as_deref());
    record.report = cut_record(found.report.as_deref());
    Some(record)
}

fn talk_record(talk: &MapTalk) -> MapTalk {
    let first_kept = talk.messages.len().saturating_sub(RECORD_MESSAGES);
    let mut record = talk.clone();
    record.messages = talk.messages[first_kept..].to_vec();
    for message in &mut record.messages {
        message.text = cut(&message.text, RECORD_CHARACTERS);
        message.summary = cut_record(message.summary.as_deref());
    }
    record
}

#[cfg(test)]
mod tests {
    use taco_protocol::{LookPlace, MapMessage, MapPeer};

    use super::*;
    use crate::agent_map::scene::{SceneBox, SceneDot};

    const SIZE: (f32, f32) = (400.0, 300.0);

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn message(at_ms: u64, text: &str) -> MapMessage {
        MapMessage {
            at_ms,
            from_terminal: true,
            text: text.to_string(),
            summary: None,
            terminal_tick: None,
            peer_tick: None,
        }
    }

    fn viewed(zoom: f32) -> Viewed {
        Viewed {
            place: LookPlace::Pinned,
            camera: Camera {
                zoom,
                offset_x: 20.0,
                offset_y: 30.0,
            },
            size: SIZE,
        }
    }

    fn scene() -> Scene {
        let outside = SceneBox {
            key: BoxKey::Outside("far".to_string()),
            x: 500.0,
            y: -200.0,
            name: "far".to_string(),
            state: None,
            width: 80.0,
            group: None,
        };
        let dot = SceneDot {
            terminal: terminal("t1"),
            id: "s1".to_string(),
            x: -120.0,
            y: 40.0,
            running: true,
            label: "job".to_string(),
            label_on_left: false,
            alpha: 1.0,
        };
        Scene {
            boxes: vec![outside],
            dots: vec![dot],
            lines: Vec::new(),
            badges: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn shown(change: Result<ViewChange, String>) -> Camera {
        match change {
            Ok(ViewChange::Show(camera)) => camera,
            other => panic!("expected a camera, got {other:?}"),
        }
    }

    #[test]
    fn an_ask_changes_the_view_only_when_it_can_and_as_it_says() {
        let scene = scene();
        let seen = viewed(1.0);
        let change = |ask: MapAsk, viewed: Option<&Viewed>, full_open: bool| {
            view_change(&ask, &scene, viewed, full_open)
        };
        let focus = |id: &str, viewed: Option<&Viewed>| {
            let target = id.to_string();
            change(MapAsk::Focus { target }, viewed, false)
        };
        let middle = (SIZE.0 / 2.0, SIZE.1 / 2.0);

        let moved = shown(change(
            MapAsk::Move { dx: 10.0, dy: -5.0 },
            Some(&seen),
            false,
        ));
        assert_eq!((moved.offset_x, moved.offset_y), (30.0, 25.0));
        let zoomed = shown(change(MapAsk::Zoom { factor: 2.0 }, Some(&seen), false));
        assert_eq!(zoomed.zoom, 2.0);

        let on_box = shown(focus("outside:far", Some(&seen)));
        assert_eq!(on_box.zoom, 1.0);
        assert_eq!(on_box.to_screen((500.0, -200.0)), middle);
        let on_dot = shown(focus("sub:t1/s1", Some(&seen)));
        assert_eq!(on_dot.zoom, LABEL_ZOOM);
        let dot_on_screen = on_dot.to_screen((-120.0, 40.0));
        assert!((dot_on_screen.0 - middle.0).abs() < 0.01);
        assert!((dot_on_screen.1 - middle.1).abs() < 0.01);
        let zoomed_in = viewed(2.0);
        let dot_from_close = shown(focus("sub:t1/s1", Some(&zoomed_in)));
        assert_eq!(dot_from_close.zoom, 2.0);

        for bad_factor in [0.0, -1.0, f32::NAN] {
            let refused = change(MapAsk::Zoom { factor: bad_factor }, Some(&seen), false);
            assert_eq!(refused, Err(BAD_FACTOR.to_string()));
        }
        let unknown = focus("sub:t1/gone", Some(&seen));
        assert_eq!(unknown, Err(unknown_text("sub:t1/gone")));
        let asks_needing_a_map = [
            MapAsk::Zoom { factor: 2.0 },
            MapAsk::Move { dx: 1.0, dy: 1.0 },
            MapAsk::Focus {
                target: "outside:far".to_string(),
            },
            MapAsk::Fit,
        ];
        for ask in asks_needing_a_map {
            assert_eq!(change(ask, None, false), Err(NOT_ON_SCREEN.to_string()));
        }

        let open = MapAsk::Full { open: true };
        let close = MapAsk::Full { open: false };
        assert_eq!(change(open.clone(), None, false), Ok(ViewChange::OpenFull));
        assert_eq!(change(open, Some(&seen), true), Ok(ViewChange::Nothing));
        assert_eq!(change(close, Some(&seen), true), Ok(ViewChange::CloseFull));
        assert_eq!(change(MapAsk::Look, None, false), Ok(ViewChange::Nothing));
    }

    #[test]
    fn a_talk_record_keeps_the_newest_messages_and_cuts_long_text() {
        let long = "x".repeat(RECORD_CHARACTERS * 2);
        let total = RECORD_MESSAGES as u64 + 5;
        let mut messages: Vec<MapMessage> = (0..total).map(|at| message(at, "hi")).collect();
        messages[total as usize - 1] = message(total - 1, &long);
        let talk = MapTalk {
            terminal: terminal("t1"),
            peer: MapPeer::Outside("far".to_string()),
            messages,
        };

        let record = talk_record(&talk);
        assert_eq!(record.messages.len(), RECORD_MESSAGES);
        assert_eq!(record.messages[0].at_ms, 5);
        let newest = record.messages.last().unwrap();
        assert_eq!(newest.at_ms, total - 1);
        assert_eq!(newest.text.chars().count(), RECORD_CHARACTERS);
    }
}
