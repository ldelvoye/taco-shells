use taco_protocol::{AgentMap, MapPeer, TerminalId};

use super::scene::{Link, SceneLine};

pub(crate) const FLOW_DASH: f32 = 6.0;
pub(crate) const FLOW_GAP: f32 = 6.0;
const FLOW_SHORTEST: f32 = 0.5;

/// How a line is drawn for the current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    Still,
    /// Dashes march from the line's `from` to its `to`.
    Forward,
    /// Dashes march from the line's `to` to its `from`.
    Backward,
}

/// How a line is drawn for the selected terminal, or for the subagent the log is narrowed to when there is one.
pub(crate) fn flow_of(
    line: &SceneLine,
    map: &AgentMap,
    selected: Option<&TerminalId>,
    narrowed: Option<&(TerminalId, String)>,
) -> Flow {
    if let Some((terminal, id)) = narrowed {
        return narrowed_flow(line, terminal, id);
    }
    let Some(terminal) = selected else {
        return Flow::Still;
    };
    match &line.link {
        Link::Subagent { terminal: own, .. } => {
            if own == terminal {
                return Flow::Forward;
            }
            Flow::Still
        }
        Link::Talk(index) => talk_flow(map, *index, terminal),
    }
}

/// Whether any line of the scene moves for this selection.
pub(crate) fn any_flows(
    lines: &[SceneLine],
    map: &AgentMap,
    selected: Option<&TerminalId>,
    narrowed: Option<&(TerminalId, String)>,
) -> bool {
    for line in lines {
        if flow_of(line, map, selected, narrowed) != Flow::Still {
            return true;
        }
    }
    false
}

/// The dashes of a marching line of this length, as distances from its start; `phase` is how far the pattern has moved.
pub(crate) fn dashes(length: f32, phase: f32) -> Vec<(f32, f32)> {
    // A length with no end would never finish the walk below.
    if !length.is_finite() {
        return Vec::new();
    }
    let period = FLOW_DASH + FLOW_GAP;
    let shift = phase.rem_euclid(period);
    let mut found = Vec::new();
    let mut start = shift - period;
    while start < length {
        let from = start.max(0.0);
        let to = (start + FLOW_DASH).min(length);
        if to - from >= FLOW_SHORTEST {
            found.push((from, to));
        }
        start += period;
    }
    found
}

fn narrowed_flow(line: &SceneLine, terminal: &TerminalId, id: &str) -> Flow {
    let Link::Subagent {
        terminal: own,
        id: line_id,
        parent,
    } = &line.link
    else {
        return Flow::Still;
    };
    if own != terminal {
        return Flow::Still;
    }
    let is_its_own = line_id == id;
    let is_a_child = parent.as_deref() == Some(id);
    if is_its_own || is_a_child {
        return Flow::Forward;
    }
    Flow::Still
}

fn talk_flow(map: &AgentMap, index: usize, terminal: &TerminalId) -> Flow {
    let Some(talk) = map.talks.get(index) else {
        return Flow::Still;
    };
    let peer_is_terminal = matches!(&talk.peer, MapPeer::Terminal(other) if other == terminal);
    if talk.terminal != *terminal && !peer_is_terminal {
        return Flow::Still;
    }
    let Some(newest) = talk.messages.last() else {
        return Flow::Still;
    };
    // From the sender to the receiver, whichever of the two is selected: the line runs from the talk's own terminal.
    if newest.from_terminal {
        return Flow::Forward;
    }
    Flow::Backward
}

#[cfg(test)]
mod tests {
    use super::*;
    use taco_protocol::{MapAgent, MapMessage, MapTalk};

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn subagent_line(owner: &str, id: &str, parent: Option<&str>) -> SceneLine {
        SceneLine {
            from: (0.0, 0.0),
            to: (1.0, 1.0),
            dashed: false,
            link: Link::Subagent {
                terminal: terminal(owner),
                id: id.to_string(),
                parent: parent.map(str::to_string),
            },
            alpha: 1.0,
        }
    }

    fn talk_line(index: usize) -> SceneLine {
        SceneLine {
            from: (0.0, 0.0),
            to: (1.0, 1.0),
            dashed: true,
            link: Link::Talk(index),
            alpha: 1.0,
        }
    }

    fn talk(own: &str, peer: &str, newest_from_terminal: bool) -> MapTalk {
        let message = MapMessage {
            at_ms: 0,
            from_terminal: newest_from_terminal,
            text: "hi".to_string(),
            summary: None,
            terminal_tick: None,
            peer_tick: None,
        };
        MapTalk {
            terminal: terminal(own),
            peer: MapPeer::Terminal(terminal(peer)),
            messages: vec![message],
        }
    }

    fn map_with(talks: Vec<MapTalk>) -> AgentMap {
        AgentMap {
            agents: Vec::<MapAgent>::new(),
            talks,
            ..AgentMap::default()
        }
    }

    #[test]
    fn the_selection_decides_which_lines_move_and_which_way() {
        let a = terminal("a");
        let direct = subagent_line("a", "s1", None);
        let nested = subagent_line("a", "s2", Some("s1"));
        let other = subagent_line("a", "s3", None);
        let theirs = subagent_line("b", "s1", None);
        let between = talk_line(0);
        let outside = talk_line(1);

        let map = map_with(vec![talk("a", "b", true), talk("b", "c", true)]);
        let flow = |line: &SceneLine, map: &AgentMap| flow_of(line, map, Some(&a), None);
        assert_eq!(flow(&direct, &map), Flow::Forward);
        assert_eq!(flow(&nested, &map), Flow::Forward);
        assert_eq!(flow(&theirs, &map), Flow::Still);
        assert_eq!(flow(&between, &map), Flow::Forward);
        assert_eq!(flow(&outside, &map), Flow::Still);

        let answered = map_with(vec![talk("a", "b", false)]);
        assert_eq!(flow(&between, &answered), Flow::Backward);
        let past_the_end = map_with(Vec::new());
        assert_eq!(flow(&between, &past_the_end), Flow::Still);

        let b = terminal("b");
        let from_the_peer = |line: &SceneLine, map: &AgentMap| flow_of(line, map, Some(&b), None);
        assert_eq!(from_the_peer(&between, &map), Flow::Forward);
        assert_eq!(from_the_peer(&between, &answered), Flow::Backward);

        let narrowed = (a.clone(), "s1".to_string());
        let narrow = |line: &SceneLine| flow_of(line, &map, Some(&a), Some(&narrowed));
        assert_eq!(narrow(&direct), Flow::Forward);
        assert_eq!(narrow(&nested), Flow::Forward);
        assert_eq!(narrow(&other), Flow::Still);
        assert_eq!(narrow(&theirs), Flow::Still);
        assert_eq!(narrow(&between), Flow::Still);
    }

    #[test]
    fn dashes_march_with_the_phase_and_are_clipped_to_the_line() {
        let at_start = vec![(0.0, 6.0), (12.0, 18.0), (24.0, 30.0)];
        assert_eq!(dashes(30.0, 0.0), at_start);
        assert_eq!(dashes(30.0, 12.0), at_start);
        assert_eq!(
            dashes(30.0, 3.0),
            vec![(3.0, 9.0), (15.0, 21.0), (27.0, 30.0)]
        );
        assert_eq!(dashes(30.0, 9.0).first(), Some(&(0.0, 3.0)));
        assert!(dashes(0.0, 5.0).is_empty());
    }
}
