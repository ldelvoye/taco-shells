use super::{AgentMap, MapMessage, MapPeer, MapSubagent, MapTalk};
use crate::ids::TerminalId;

/// The strength at or below which a line leaves the map.
pub const GONE_AT: f32 = 0.125;
/// The most strength a talk line can hold.
pub const TALK_CAP: f32 = 3.0;
// GONE_AT is three halvings of a fresh line's 1.
const HALVINGS_TO_GONE: f32 = 3.0;
const SUBAGENT_GONE_AFTER_TICKS: f32 = 4.0;
const MESSAGE_GONE_AFTER_TICKS: f32 = 9.0;

/// Whether a line of this strength has left the map.
pub fn is_gone(strength: f32) -> bool {
    strength <= GONE_AT
}

/// 1 faded over `ticks` of aging, reaching `GONE_AT` at `gone_after`.
fn faded(ticks: u64, gone_after: f32) -> f32 {
    let halvings = HALVINGS_TO_GONE * ticks as f32 / gone_after;
    (-halvings).exp2()
}

/// The ticks an end has taken since its stamp, leaving out the ones that were this talk's own later messages.
fn aged(ticks: Option<u64>, stamp: Option<u64>, own_later_messages: u64) -> Option<u64> {
    let ticks = ticks?;
    let stamp = stamp?;
    let since = ticks.saturating_sub(stamp);
    Some(since.saturating_sub(own_later_messages))
}

impl AgentMap {
    /// A terminal's tick count; 0 when it has none.
    pub fn ticks_of(&self, terminal: &TerminalId) -> u64 {
        let found = self.ticks.get(terminal);
        found.copied().unwrap_or(0)
    }
}

impl MapSubagent {
    /// 1 while running; once finished, fading to gone over 4 of its terminal's ticks.
    pub fn strength(&self, ticks: u64) -> f32 {
        if self.running {
            return 1.0;
        }
        let Some(finished) = self.finished_tick else {
            return 1.0;
        };
        let since = ticks.saturating_sub(finished);
        faded(since, SUBAGENT_GONE_AFTER_TICKS)
    }
}

impl MapTalk {
    /// The sum of its messages, each fading to gone over 9 ticks of whichever end has aged it more, capped at `TALK_CAP`.
    pub fn strength(&self, map: &AgentMap) -> f32 {
        let terminal_ticks = Some(map.ticks_of(&self.terminal));
        let peer_ticks = match &self.peer {
            MapPeer::Terminal(peer) => Some(map.ticks_of(peer)),
            MapPeer::Outside(_) => None,
        };
        let mut terminal_later_messages = 0;
        let mut peer_later_messages = 0;
        let mut total = 0.0;
        for message in self.messages.iter().rev() {
            let age = oldest_age(
                message,
                terminal_ticks,
                peer_ticks,
                terminal_later_messages,
                peer_later_messages,
            );
            if let Some(age) = age {
                total += faded(age, MESSAGE_GONE_AFTER_TICKS);
            }
            if message.terminal_tick.is_some() {
                terminal_later_messages += 1;
            }
            if message.peer_tick.is_some() {
                peer_later_messages += 1;
            }
        }
        total.min(TALK_CAP)
    }
}

fn oldest_age(
    message: &MapMessage,
    terminal_ticks: Option<u64>,
    peer_ticks: Option<u64>,
    terminal_later_messages: u64,
    peer_later_messages: u64,
) -> Option<u64> {
    let terminal_age = aged(
        terminal_ticks,
        message.terminal_tick,
        terminal_later_messages,
    );
    let peer_age = aged(peer_ticks, message.peer_tick, peer_later_messages);
    let ages = [terminal_age, peer_age];
    ages.into_iter().flatten().max()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn subagent(running: bool, finished_tick: Option<u64>) -> MapSubagent {
        MapSubagent {
            id: "s".to_string(),
            parent: None,
            description: None,
            brief: None,
            kind: None,
            batch: 0,
            running,
            steps: 0,
            recent_steps: Vec::new(),
            report: None,
            started_ms: 0,
            stopped_ms: None,
            finished_tick,
        }
    }

    fn message(terminal_tick: Option<u64>, peer_tick: Option<u64>) -> MapMessage {
        MapMessage {
            at_ms: 0,
            from_terminal: true,
            text: String::new(),
            summary: None,
            terminal_tick,
            peer_tick,
        }
    }

    fn talk(peer: MapPeer, messages: Vec<MapMessage>) -> MapTalk {
        MapTalk {
            terminal: terminal("a"),
            peer,
            messages,
        }
    }

    fn map_at(ticks: &[(&str, u64)]) -> AgentMap {
        let ticks: BTreeMap<TerminalId, u64> = ticks
            .iter()
            .map(|(name, count)| (terminal(name), *count))
            .collect();
        AgentMap {
            ticks,
            ..AgentMap::default()
        }
    }

    #[test]
    fn a_line_fades_on_its_agents_ticks_and_pops_out_at_an_eighth() {
        assert_eq!(subagent(true, None).strength(1_000), 1.0);

        let finished = subagent(false, Some(10));
        assert!(!is_gone(finished.strength(13)));
        assert!(is_gone(finished.strength(14)));

        let outside = talk(
            MapPeer::Outside("x".to_string()),
            vec![message(Some(5), None)],
        );
        assert!(!is_gone(outside.strength(&map_at(&[("a", 13)]))));
        assert!(is_gone(outside.strength(&map_at(&[("a", 14)]))));

        let between = talk(
            MapPeer::Terminal(terminal("b")),
            vec![message(Some(5), Some(7))],
        );
        let both = map_at(&[("a", 8), ("b", 8)]);
        assert_eq!(between.strength(&both), 0.5);

        let back_to_back = |count: u64| {
            let messages = (1..=count).map(|tick| message(Some(tick), None)).collect();
            talk(MapPeer::Outside("x".to_string()), messages)
        };
        assert_eq!(back_to_back(3).strength(&map_at(&[("a", 3)])), 3.0);
        assert_eq!(back_to_back(6).strength(&map_at(&[("a", 6)])), TALK_CAP);

        let unstamped = talk(MapPeer::Outside("x".to_string()), vec![message(None, None)]);
        assert_eq!(unstamped.strength(&map_at(&[("a", 50)])), 0.0);
    }
}
