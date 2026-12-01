use chrono::{Local, TimeZone};
use gpui::{
    AppContext, Context, Div, FontWeight, HighlightStyle, IntoElement, ParentElement, Render,
    Stateful, StatefulInteractiveElement, Styled, StyledText, Window, div, px,
};
use taco_protocol::{AgentMap, MapMessage, MapSubagent, MapTalk, TerminalId};

use super::{cut, step_count, subagent_summary};
use crate::agent_map::scene::{BoxKey, Scene, SceneBox, SceneDot, digest_of, talk_ends};
use crate::look::{FONT_FAMILY, Look};

const TIP_TEXT_SIZE: f32 = 12.0;
const TIP_MAX_WIDTH: f32 = 280.0;
const TIP_PADDING_X: f32 = 11.0;
const TIP_PADDING_Y: f32 = 9.0;
const TIP_RADIUS: f32 = 8.0;
const TIP_GAP: f32 = 4.0;
// Keeps the card clear of the pointer it opens under.
const TIP_OFFSET: f32 = 13.0;
const TIP_CHARACTERS: usize = 200;
const MESSAGE_TEXT_CHARACTERS: usize = 160;
const MESSAGES_SHOWN: usize = 6;
const ASKED_LEAD: &str = "Asked: ";
const REPORTED_LEAD: &str = "Reported: ";

/// What a tooltip on the map says: a bold first line, then its lines.
#[derive(Clone)]
pub(crate) struct Tip {
    title: String,
    lines: Vec<TipLine>,
}

#[derive(Clone)]
enum TipLine {
    Plain(String),
    Muted(String),
    Led {
        lead: String,
        text: String,
    },
    Said {
        lead: String,
        digest: String,
        text: Option<String>,
    },
}

struct TipView {
    tip: Tip,
    look: Look,
}

impl Tip {
    /// The tooltip as lines of plain text, its title first.
    pub(crate) fn text_lines(&self) -> Vec<String> {
        let mut lines = vec![self.title.clone()];
        for line in &self.lines {
            match line {
                TipLine::Plain(text) | TipLine::Muted(text) => lines.push(text.clone()),
                TipLine::Led { lead, text } => lines.push(format!("{lead}{text}")),
                TipLine::Said { lead, digest, text } => {
                    lines.push(format!("{lead}{digest}"));
                    if let Some(text) = text {
                        lines.push(text.clone());
                    }
                }
            }
        }
        lines
    }
}

impl Render for TipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let title = div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.tip.title.clone());
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(TIP_GAP))
            .max_w(px(TIP_MAX_WIDTH))
            .px(px(TIP_PADDING_X))
            .py(px(TIP_PADDING_Y))
            .rounded(px(TIP_RADIUS))
            .border_1()
            .border_color(look.hairline)
            .bg(look.selected_card)
            .shadow(look.card_shadow())
            .font_family(FONT_FAMILY)
            .text_size(px(TIP_TEXT_SIZE))
            .text_color(look.text)
            .child(title);
        for line in &self.tip.lines {
            card = card.child(line_element(line, look));
        }
        div().pl(px(TIP_OFFSET)).pt(px(TIP_OFFSET)).child(card)
    }
}

/// The element with this tooltip on hover.
pub(super) fn with_tip(
    element: Stateful<Div>,
    tip: impl Fn() -> Tip + 'static,
    look: &Look,
) -> Stateful<Div> {
    let look = look.clone();
    element.tooltip(move |_, cx| {
        let shown = TipView {
            tip: tip(),
            look: look.clone(),
        };
        cx.new(|_| shown).into()
    })
}

/// A subagent's tooltip: its description, how it stands, what it was asked and what it reported.
pub(crate) fn dot_tip(dot: &SceneDot, map: &AgentMap) -> Tip {
    let mut lines = Vec::new();
    if let Some(subagent) = subagent_of(map, &dot.terminal, &dot.id) {
        lines.push(TipLine::Muted(standing(subagent)));
        if let Some(brief) = &subagent.brief {
            lines.push(led(ASKED_LEAD, brief));
        }
        if let Some(report) = &subagent.report {
            lines.push(led(REPORTED_LEAD, report));
        }
    }
    Tip {
        title: dot.label.clone(),
        lines,
    }
}

/// An agent's tooltip: its name, its subagents, and its now line when it is the selected one.
pub(crate) fn box_tip(one: &SceneBox, scene: &Scene, now_line: Option<&str>) -> Tip {
    let mut lines = Vec::new();
    if let BoxKey::Agent(terminal) = &one.key {
        let summary = subagent_summary(scene, terminal);
        lines.push(TipLine::Muted(summary));
        if let Some(now) = now_line {
            lines.push(TipLine::Plain(now.to_string()));
        }
    }
    Tip {
        title: one.name.clone(),
        lines,
    }
}

/// A talk's tooltip: its newest messages with their times and senders.
pub(crate) fn badge_tip(talk: &MapTalk, scene: &Scene) -> Tip {
    let (own_key, peer_key) = talk_ends(talk);
    let own = name_of(scene, &own_key);
    let peer = name_of(scene, &peer_key);
    let first_shown = talk.messages.len().saturating_sub(MESSAGES_SHOWN);
    let newest = &talk.messages[first_shown..];
    let mut lines = Vec::new();
    for message in newest {
        let mut sender = &peer;
        if message.from_terminal {
            sender = &own;
        }
        let at = clock(message.at_ms);
        let lead = format!("{at} {sender}: ");
        lines.push(said(&lead, message));
    }
    Tip {
        title: format!("{own} and {peer}"),
        lines,
    }
}

fn line_element(line: &TipLine, look: &Look) -> Div {
    match line {
        TipLine::Plain(text) => div().child(text.clone()),
        TipLine::Muted(text) => div().text_color(look.secondary_text).child(text.clone()),
        TipLine::Led { lead, text } => led_element(lead, text, look),
        TipLine::Said { lead, digest, text } => {
            let first = led_element(lead, digest, look);
            let mut shown = div().flex().flex_col().child(first);
            if let Some(text) = text {
                let below = div().text_color(look.secondary_text).child(text.clone());
                shown = shown.child(below);
            }
            shown
        }
    }
}

fn led_element(lead: &str, text: &str, look: &Look) -> Div {
    let whole = format!("{lead}{text}");
    let muted = HighlightStyle {
        color: Some(look.secondary_text),
        ..HighlightStyle::default()
    };
    let styled = StyledText::new(whole).with_highlights([(0..lead.len(), muted)]);
    div().child(styled)
}

fn led(lead: &str, text: &str) -> TipLine {
    TipLine::Led {
        lead: lead.to_string(),
        text: cut(text, TIP_CHARACTERS),
    }
}

fn said(lead: &str, message: &MapMessage) -> TipLine {
    let digest = digest_of(message);
    let words: Vec<&str> = message.text.split_whitespace().collect();
    let collapsed = words.join(" ");
    let mut text = None;
    if digest != collapsed {
        text = Some(cut(&message.text, MESSAGE_TEXT_CHARACTERS));
    }
    TipLine::Said {
        lead: lead.to_string(),
        digest: cut(&digest, TIP_CHARACTERS),
        text,
    }
}

fn subagent_of<'a>(map: &'a AgentMap, terminal: &TerminalId, id: &str) -> Option<&'a MapSubagent> {
    let agent = map
        .agents
        .iter()
        .find(|agent| agent.terminal == *terminal)?;
    agent.subagents.iter().find(|subagent| subagent.id == id)
}

fn standing(subagent: &MapSubagent) -> String {
    let steps = step_count(subagent.steps);
    if subagent.running {
        return format!("Running · {steps} so far");
    }
    let Some(stopped_ms) = subagent.stopped_ms else {
        return format!("Reported back · {steps}");
    };
    let at = clock(stopped_ms);
    format!("Reported back at {at} · {steps}")
}

fn clock(at_ms: u64) -> String {
    let Ok(signed) = i64::try_from(at_ms) else {
        return String::new();
    };
    let Some(at) = Local.timestamp_millis_opt(signed).single() else {
        return String::new();
    };
    at.format("%H:%M").to_string()
}

fn name_of(scene: &Scene, key: &BoxKey) -> String {
    let found = scene.boxes.iter().find(|one| one.key == *key);
    if let Some(one) = found {
        return one.name.clone();
    }
    match key {
        BoxKey::Agent(terminal) => terminal.0.clone(),
        BoxKey::Outside(label) => label.clone(),
    }
}
