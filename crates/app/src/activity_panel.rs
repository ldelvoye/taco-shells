//! Agent Activity drawn as a list: the lines `activity_log` reads from the entries, newest first.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, TimeZone};
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, div, px, rgb, svg,
};
use taco_protocol::{
    AgentRow, Author, MapSubagent, Peer, PrState, RowState, SharedTarget, SharedThing, StartSource,
    TerminalId,
};
use taco_services::AgentSetupNotice;

use crate::activity_log::{ActivityLog, LogItem, Stretch, StretchStep, log_items, preview};
use crate::agent_map::scene::UNNAMED_SUBAGENT;
use crate::agent_map::view::{MapInput, PINNED_HEIGHT, map_view, step_count, subagent_summary};
use crate::assets::{DOCUMENT_ICON, IMAGE_ICON, LINK_ICON, PULL_REQUEST_ICON, TEXT_ICON};
use crate::look::{Look, SMALL_TEXT_SIZE};
use crate::parts;
use crate::shared_view::{is_image, opens};
use crate::shell::shell_orange;
use crate::terminal_list::state_mark;
use crate::window::WindowView;

mod setup_line;
mod step_lines;

use setup_line::{no_agent_element, no_agent_for, setup_card, shows_beside_agent};
use step_lines::{fold_label, step_line, step_lines};

const SCROLL_ID: &str = "activity-scroll";
const OLDER_ID: &str = "activity-older";
const EMPTY_LOG_TEXT: &str = "Nothing in this agent's log yet.";
const NEEDS_HEADING: &str = "Needs you.";
const SHOW_OLDER: &str = "Show older";
const SHOW_ALL: &str = "Show all";
const SHOW_LESS: &str = "Show less";
const LOAD_EARLIER: &str = "Load earlier steps";
const NOTE_LABEL: &str = "Agent";
const UNNOTED_LABEL: &str = "No note from the agent";
const WORKING_LABEL: &str = "Steps so far";
const ASKED_LABEL: &str = "You asked";
const ASKED_FOR_NOTE_LABEL: &str = "The app asked for a note";
const BACKGROUND_FINISHED_LABEL: &str = "Background task finished";
const BACKGROUND_FAILED_LABEL: &str = "Background task failed";
const SESSION_NOTICE_LABEL: &str = "Notice from another session";
const STEP_FONT: &str = "Menlo";
const STEP_TEXT_SIZE: f32 = 11.;
const PANEL_PADDING: f32 = 12.;
const CARD_PADDING: f32 = 10.;
const CARD_RADIUS: f32 = 8.;
const AUTHOR_DOT: f32 = 6.;
const APP_DOT_ALPHA: f32 = 0.55;
const LABEL_GAP: f32 = 6.;
const BODY_INDENT: f32 = AUTHOR_DOT + LABEL_GAP;
const LINE_GAP: f32 = 4.;
const ITEM_PADDING: f32 = 9.;
const RULE_GAP: f32 = 8.;
const QUIET_PADDING: f32 = 6.;
const SHARED_ALL_ID: &str = "activity-shared-all";
/// The ink on the shell orange, in both appearances: 6.53:1.
const NOW_INK: u32 = 0x2B211C;
const NOW_TEXT_SIZE: f32 = 13.5;
const NOW_LINES: usize = 4;
const NOW_RADIUS: f32 = 10.;
const NOW_PADDING_X: f32 = 14.;
const NOW_PADDING_Y: f32 = 11.;
const TOP_GAP: f32 = 14.;
const SHARED_HEADING: &str = "SHARED";
const SHARED_HEADING_SIZE: f32 = 10.5;
const SHARED_SHOWN: usize = 5;
const SHARED_ICON_SIZE: f32 = 16.;
const SHARED_RADIUS: f32 = 9.;
const SHOW_FEWER: &str = "Show fewer";
const AGENTS_HEADING: &str = "AGENTS";
const CAPTION_GAP: f32 = 8.;
const MAP_SECTION_GAP: f32 = 6.;
const SHOWING_ID: &str = "activity-show-everything";
const SHOW_EVERYTHING: &str = "Show everything";
const MAP_IN_MIDDLE: &str = "The map is open in the middle.";
const BACK_TO_TERMINAL_ID: &str = "activity-map-back-to-terminal";
const BACK_TO_TERMINAL: &str = "Back to the terminal";
const REPORTED_LABEL: &str = "Reported back";
const ASKED_BY_AGENT_LABEL: &str = "Asked by the agent";
const BAR_PADDING_X: f32 = 10.;
const BAR_PADDING_Y: f32 = 6.;
const BAR_GAP: f32 = 8.;
const PILL_RADIUS: f32 = 8.;
const NO_LONGER_SHARED: &str = "no longer in Shared";
const FAILED_MARK: &str = "×";
const FAILED_WITHOUT_ERROR: &str = "It failed.";
pub const MS_PER_MINUTE: u64 = 60_000;
const MINUTES_PER_HOUR: u64 = 60;

/// Everything one drawing of the panel reads.
pub struct ActivityInput<'a> {
    pub terminal: Option<&'a TerminalId>,
    pub agent_row: Option<&'a AgentRow>,
    pub agent_name: &'a str,
    pub notices: &'a [AgentSetupNotice],
    pub log: &'a ActivityLog,
    /// The stretch numbers whose steps are shown.
    pub folds_open: &'a HashSet<u64>,
    /// The `seq` of each long text shown whole.
    pub texts_open: &'a HashSet<u64>,
    /// Whether Shared lists every thing rather than the newest few.
    pub shared_all_shown: bool,
    pub now_ms: u64,
    pub look: &'a Look,
    /// The pinned map; none when it has no box to draw.
    pub map: Option<MapInput<'a>>,
    /// Whether the map is open in the middle, so the panel says so in place of drawing it.
    pub map_in_middle: bool,
    /// The subagent the log is narrowed to; none shows the whole log.
    pub narrowed: Option<&'a MapSubagent>,
}

struct PillInk {
    wash: Hsla,
    text: Hsla,
}

/// Who wrote a line, which picks its colour.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Who {
    Agent,
    User,
    OtherAgent,
    App,
}

impl Who {
    fn of(author: &Author) -> Self {
        match author {
            Author::Agent => Self::Agent,
            Author::User => Self::User,
            Author::OtherAgent(_) => Self::OtherAgent,
            Author::App => Self::App,
        }
    }

    fn ink(self, look: &Look) -> Hsla {
        match self {
            Self::Agent => look.agent_ink,
            Self::User => look.user_ink,
            Self::OtherAgent => look.other_agent_ink,
            Self::App => look.secondary_text,
        }
    }

    fn dot(self, look: &Look) -> Hsla {
        match self {
            Self::Agent => shell_orange(),
            Self::App => look.secondary_text.opacity(APP_DOT_ALPHA),
            Self::User | Self::OtherAgent => self.ink(look),
        }
    }
}

pub fn activity_panel(input: &ActivityInput, cx: &mut Context<WindowView>) -> Div {
    let look = input.look;
    let mut content = div()
        .id(SCROLL_ID)
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(PANEL_PADDING))
        .p(px(PANEL_PADDING));
    if let Some(row) = input.agent_row
        && row.session_id.is_none()
    {
        let name = input.agent_name;
        let text = format!("{name} shows its status here, but not a log yet.");
        let explanation = div().text_color(look.secondary_text).child(text);
        let status = status_line(row, input.now_ms, look);
        content = content.children(status);
        if let Some(map) = &input.map {
            let section = map_section(map, input.map_in_middle, cx);
            content = content.child(section);
        }
        content = content.child(explanation);
    } else if let Some(row) = input.agent_row {
        let setup = no_agent_for(input);
        if shows_beside_agent(&setup) {
            content = content.child(setup_card(&setup, look, cx));
        }
        if row.state == RowState::Needs
            && let Some(question) = &row.question
        {
            content = content.child(question_card(question, look));
        }
        content = content.child(log_section(input, row, cx));
    } else {
        let line = no_agent_for(input);
        content = content.child(no_agent_element(&line, look, cx));
    }
    div().size_full().child(content)
}

/// Milliseconds since the Unix epoch, as the log's `at_ms` counts them.
pub fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH);
    let Ok(elapsed) = since_epoch else {
        return 0;
    };
    let millis = elapsed.as_millis();
    let Ok(fitted) = u64::try_from(millis) else {
        return u64::MAX;
    };
    fitted
}

fn peer_name(peer: &Peer) -> String {
    if let Some(name) = &peer.name {
        return name.clone();
    }
    if let Some(address) = &peer.address {
        return address.clone();
    }
    "another agent".to_string()
}

fn shared_label(by: &Author) -> String {
    match by {
        Author::Agent => "Agent shared".to_string(),
        Author::User => "You shared".to_string(),
        Author::OtherAgent(peer) => format!("{} shared", peer_name(peer)),
        Author::App => "The app found".to_string(),
    }
}

fn session_words(source: StartSource) -> &'static str {
    match source {
        StartSource::New => "New session",
        StartSource::Resumed => "Session resumed",
        StartSource::Compacted => "Continued after compacting",
        StartSource::Cleared => "Session cleared",
    }
}

fn local_time(ms: u64) -> Option<DateTime<Local>> {
    let signed = i64::try_from(ms).ok()?;
    Local.timestamp_millis_opt(signed).single()
}

fn time_label(at_ms: u64, now_ms: u64) -> String {
    let Some(at) = local_time(at_ms) else {
        return String::new();
    };
    let Some(now) = local_time(now_ms) else {
        return String::new();
    };
    if at.date_naive() == now.date_naive() {
        return at.format("%H:%M").to_string();
    }
    at.format("%b %-d").to_string()
}

fn finished_text(since_ms: u64, now_ms: u64) -> String {
    let elapsed = now_ms.saturating_sub(since_ms);
    let minutes = elapsed / MS_PER_MINUTE;
    if minutes < 1 {
        return "Finished just now".to_string();
    }
    if minutes == 1 {
        return "Finished 1 minute ago".to_string();
    }
    if minutes < MINUTES_PER_HOUR {
        return format!("Finished {minutes} minutes ago");
    }
    let hours = minutes / MINUTES_PER_HOUR;
    if hours == 1 {
        return "Finished 1 hour ago".to_string();
    }
    format!("Finished {hours} hours ago")
}

fn now_text(row: &AgentRow, now_ms: u64) -> Option<String> {
    match row.state {
        RowState::Working => Some("Working".to_string()),
        RowState::Needs => Some("Waiting for your answer".to_string()),
        RowState::Done => Some(finished_text(row.state_since_ms, now_ms)),
        RowState::Idle if row.session_id.is_none() => Some("Idle".to_string()),
        RowState::Idle => None,
    }
}

fn element_id(kind: &str, number: u64) -> ElementId {
    let prefixed = format!("activity-{kind}");
    parts::element_id(&prefixed, number)
}

fn question_card(question: &str, look: &Look) -> Div {
    let mark = state_mark(Some(RowState::Needs), look);
    let heading = div().font_weight(FontWeight::SEMIBOLD).child(NEEDS_HEADING);
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(mark)
        .child(heading);
    card(look)
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(head)
        .child(question.to_string())
}

fn card(look: &Look) -> Div {
    div()
        .p(px(CARD_PADDING))
        .bg(look.selected_card)
        .border_1()
        .border_color(look.hairline)
        .rounded(px(CARD_RADIUS))
}

fn quiet_button(id: ElementId, label: &str, look: &Look) -> Stateful<Div> {
    let veil = look.veil;
    div()
        .id(id)
        .flex_none()
        .px(px(QUIET_PADDING))
        .py(px(2.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(SMALL_TEXT_SIZE))
        .text_color(look.secondary_text)
        .hover(move |style| style.bg(veil))
        .child(label.to_string())
}

// The label lines up with the text above it, the button's padding hanging out to the left.
fn aligned_button(id: ElementId, label: &str, look: &Look) -> Stateful<Div> {
    let button = quiet_button(id, label, look);
    button.ml(px(-QUIET_PADDING))
}

fn status_line(row: &AgentRow, now_ms: u64, look: &Look) -> Option<Div> {
    let text = now_text(row, now_ms)?;
    let mark = state_mark(Some(row.state), look);
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(mark)
        .child(text);
    Some(header)
}

fn log_section(input: &ActivityInput, row: &AgentRow, cx: &mut Context<WindowView>) -> Div {
    let look = input.look;
    let mut section = div().flex().flex_col();
    let mut top = Vec::new();
    if let Some(now) = &input.log.board.now {
        top.push(now_card(now, row, input));
    } else if let Some(header) = status_line(row, input.now_ms, look) {
        top.push(header);
    }
    if let Some(map) = &input.map {
        top.push(map_section(map, input.map_in_middle, cx));
    }
    if let Some(shared) = shared_section(input, cx) {
        top.push(shared);
    }
    if !top.is_empty() {
        let above_the_log = div()
            .flex()
            .flex_col()
            .gap(px(TOP_GAP))
            .pb(px(ITEM_PADDING))
            .border_b_1()
            .border_color(look.hairline)
            .children(top);
        section = section.child(above_the_log);
    }
    if let Some(subagent) = input.narrowed {
        let bar = narrowed_bar(subagent, input.look, cx);
        let entries = narrowed_entries(subagent, input);
        return section.child(bar).children(entries);
    }
    let agent_working = matches!(row.state, RowState::Working | RowState::Needs);
    let items = log_items(input.log, agent_working);
    if items.is_empty() {
        let nothing = div()
            .pt(px(ITEM_PADDING))
            .text_color(look.secondary_text)
            .child(EMPTY_LOG_TEXT);
        section = section.child(nothing);
    }
    for item in &items {
        let shown = item_element(item, input, cx);
        section = section.child(shown);
    }
    if !input.log.complete && !input.log.entries.is_empty() {
        let label = aligned_button(OLDER_ID.into(), SHOW_OLDER, look);
        let older = label.on_click(cx.listener(|view, _, _, _| view.show_older()));
        let placed = div().flex().pt(px(ITEM_PADDING)).child(older);
        section = section.child(placed);
    }
    section
}

/// The agent's own line on what it is doing, on the shell's orange, with the row's state under it.
fn now_card(now: &str, row: &AgentRow, input: &ActivityInput) -> Div {
    let look = input.look;
    let ink: Hsla = rgb(NOW_INK).into();
    let line = div()
        .text_size(px(NOW_TEXT_SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .line_clamp(NOW_LINES)
        .text_ellipsis()
        .child(now.to_string());
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(NOW_PADDING_X))
        .py(px(NOW_PADDING_Y))
        .rounded(px(NOW_RADIUS))
        .bg(shell_orange())
        .text_color(ink)
        .child(line);
    if let Some(state) = now_text(row, input.now_ms) {
        let mut inked = look.clone();
        inked.working = ink;
        inked.done = ink;
        inked.needs = ink;
        let mark = state_mark(Some(row.state), &inked);
        let state_line = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(SMALL_TEXT_SIZE))
            .child(mark)
            .child(state);
        card = card.child(state_line);
    }
    card
}

fn map_section(map: &MapInput, in_middle: bool, cx: &mut Context<WindowView>) -> Div {
    let look = map.look;
    let heading = div()
        .flex_none()
        .text_size(px(SHARED_HEADING_SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(look.agent_ink)
        .child(AGENTS_HEADING);
    let mut summary_text = String::new();
    if let Some(terminal) = map.selected {
        summary_text = subagent_summary(&map.scene, terminal);
    }
    let summary = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(SMALL_TEXT_SIZE))
        .text_color(look.secondary_text)
        .child(summary_text);
    let caption = div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(CAPTION_GAP))
        .child(heading)
        .child(summary);
    let section = div()
        .flex()
        .flex_col()
        .gap(px(MAP_SECTION_GAP))
        .child(caption);
    if in_middle {
        let line = open_in_middle_line(look, cx);
        return section.child(line);
    }
    let height = px(PINNED_HEIGHT).into();
    let drawn = map_view(map, height, cx);
    section.child(drawn)
}

fn open_in_middle_line(look: &Look, cx: &mut Context<WindowView>) -> Div {
    let words = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(look.secondary_text)
        .child(MAP_IN_MIDDLE);
    let button = quiet_button(BACK_TO_TERMINAL_ID.into(), BACK_TO_TERMINAL, look);
    let back = button.on_click(cx.listener(|view, _, _, cx| view.close_full_map(cx)));
    div()
        .flex()
        .items_center()
        .gap(px(BAR_GAP))
        .px(px(BAR_PADDING_X))
        .py(px(BAR_PADDING_Y))
        .rounded(px(CARD_RADIUS))
        .bg(look.veil)
        .child(words)
        .child(back)
}

fn narrowed_bar(subagent: &MapSubagent, look: &Look, cx: &mut Context<WindowView>) -> Div {
    let mut state = RowState::Done;
    if subagent.running {
        state = RowState::Working;
    }
    let mark = state_mark(Some(state), look);
    let mut description = UNNAMED_SUBAGENT;
    if let Some(named) = &subagent.description {
        description = named;
    }
    let words = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(format!("Showing {description}"));
    let button = quiet_button(SHOWING_ID.into(), SHOW_EVERYTHING, look);
    let clear = button.on_click(cx.listener(|view, _, _, cx| view.show_everything(cx)));
    div()
        .flex()
        .items_center()
        .gap(px(BAR_GAP))
        .mt(px(ITEM_PADDING))
        .px(px(BAR_PADDING_X))
        .py(px(BAR_PADDING_Y))
        .rounded(px(CARD_RADIUS))
        .bg(look.strong_veil)
        .child(mark)
        .child(words)
        .child(clear)
}

fn narrowed_entries(subagent: &MapSubagent, input: &ActivityInput) -> Vec<AnyElement> {
    let mut shown = Vec::new();
    if let Some(report) = &subagent.report {
        let mut reported_at = subagent.started_ms;
        if let Some(stopped) = subagent.stopped_ms {
            reported_at = stopped;
        }
        let said = div().min_w_0().child(report.clone()).into_any_element();
        shown.push(entry(
            Who::Agent,
            REPORTED_LABEL,
            reported_at,
            vec![said],
            input,
        ));
    }
    let mut steps_label = WORKING_LABEL.to_string();
    if !subagent.running {
        steps_label = step_count(subagent.steps);
    }
    let recent: Vec<StretchStep> = subagent
        .recent_steps
        .iter()
        .cloned()
        .map(StretchStep::Step)
        .collect();
    let mut steps_body = Vec::new();
    if !recent.is_empty() {
        let list = step_list(&recent, input.look);
        steps_body.push(list.into_any_element());
    }
    let steps = entry(
        Who::App,
        &steps_label,
        subagent.started_ms,
        steps_body,
        input,
    );
    shown.push(steps);
    if let Some(brief) = &subagent.brief {
        let said = div().min_w_0().child(brief.clone()).into_any_element();
        let asked = entry(
            Who::Agent,
            ASKED_BY_AGENT_LABEL,
            subagent.started_ms,
            vec![said],
            input,
        );
        shown.push(asked);
    }
    shown
}

fn shown_count(total: usize, all_shown: bool) -> usize {
    if all_shown {
        return total;
    }
    total.min(SHARED_SHOWN)
}

fn has_more_than_shown(total: usize) -> bool {
    total > SHARED_SHOWN
}

/// A pull request's state as last observed, "Open, seen 12:04"; none when nothing has observed it.
fn pull_request_state(state: PrState, checked_ms: Option<u64>, now_ms: u64) -> Option<String> {
    let checked = checked_ms?;
    let word = match state {
        PrState::Open => "Open",
        PrState::Draft => "Draft",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
    };
    let seen = time_label(checked, now_ms);
    Some(format!("{word}, seen {seen}"))
}

fn pull_request_ink(state: PrState, look: &Look) -> PillInk {
    match state {
        PrState::Open => PillInk {
            wash: look.tint(look.working),
            text: look.working_text,
        },
        PrState::Draft => PillInk {
            wash: look.tint(look.secondary_text),
            text: look.secondary_text,
        },
        PrState::Merged => PillInk {
            wash: look.tint(look.done),
            text: look.done_text,
        },
        PrState::Closed => PillInk {
            wash: look.tint(look.needs),
            text: look.needs,
        },
    }
}

fn target_icon(target: &SharedTarget) -> &'static str {
    match target {
        SharedTarget::Text { .. } => TEXT_ICON,
        SharedTarget::File { path } if is_image(path) => IMAGE_ICON,
        SharedTarget::File { .. } => DOCUMENT_ICON,
        SharedTarget::Link { .. } => LINK_ICON,
        SharedTarget::PullRequest { .. } => PULL_REQUEST_ICON,
    }
}

fn sharer_name(by: &Author) -> String {
    match by {
        Author::Agent => "agent".to_string(),
        Author::User => "you".to_string(),
        Author::OtherAgent(peer) => peer_name(peer),
        Author::App => "the app".to_string(),
    }
}

/// What the agent and the app shared, newest first, in one card.
fn shared_section(input: &ActivityInput, cx: &mut Context<WindowView>) -> Option<Div> {
    let shared = &input.log.board.shared;
    if shared.is_empty() {
        return None;
    }
    let look = input.look;
    let heading_text = format!("{SHARED_HEADING} · {}", shared.len());
    let heading = div()
        .text_size(px(SHARED_HEADING_SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(look.agent_ink)
        .child(heading_text);
    let count = shown_count(shared.len(), input.shared_all_shown);
    let mut card = div()
        .flex()
        .flex_col()
        .rounded(px(SHARED_RADIUS))
        .border_1()
        .border_color(look.hairline)
        .bg(look.selected_card);
    let shown = shared.iter().take(count).enumerate();
    for (index, thing) in shown {
        let ruled_above = index > 0;
        let row = shared_row(thing, ruled_above, input, cx);
        card = card.child(row);
    }
    let mut section = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.))
        .child(heading)
        .child(card.w_full());
    if has_more_than_shown(shared.len()) {
        let mut label = format!("Show all {}", shared.len());
        if input.shared_all_shown {
            label = SHOW_FEWER.to_string();
        }
        let button = aligned_button(SHARED_ALL_ID.into(), &label, look);
        let toggle = button.on_click(cx.listener(|view, _, _, cx| view.toggle_shared_all(cx)));
        section = section.child(toggle);
    }
    Some(section)
}

/// A share's title in the log, which opens the thing while it is still in Shared.
fn shared_mention(
    id: u64,
    title: &str,
    input: &ActivityInput,
    cx: &mut Context<WindowView>,
) -> AnyElement {
    let look = input.look;
    let mut in_shared = input.log.board.shared.iter();
    let found = in_shared.find(|thing| thing.id == id);
    let Some(thing) = found else {
        let gone = div()
            .text_color(look.secondary_text)
            .child(NO_LONGER_SHARED);
        return div()
            .flex()
            .flex_wrap()
            .gap_x(px(6.))
            .child(title.to_string())
            .child(gone)
            .into_any_element();
    };
    let words = div().min_w_0().child(title.to_string());
    if !opens(&thing.target) {
        return words.into_any_element();
    }
    let hover_ink = look.agent_ink;
    let clicked = thing.clone();
    words
        .id(element_id("mention", id))
        .cursor_pointer()
        .hover(move |style| style.text_color(hover_ink))
        .on_click(cx.listener(move |view, _, _, cx| view.open_shared(&clicked, cx)))
        .into_any_element()
}

fn shared_row(
    thing: &SharedThing,
    ruled_above: bool,
    input: &ActivityInput,
    cx: &mut Context<WindowView>,
) -> AnyElement {
    let look = input.look;
    let icon_path = target_icon(&thing.target);
    let icon = svg()
        .path(icon_path)
        .size(px(SHARED_ICON_SIZE))
        .flex_none()
        .mt(px(1.))
        .text_color(shell_orange());
    let title = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .font_weight(FontWeight::MEDIUM)
        .child(thing.title.clone());
    let who = Who::of(&thing.by);
    let dot = div()
        .flex_none()
        .size(px(AUTHOR_DOT))
        .rounded_full()
        .bg(who.dot(look));
    let name = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(sharer_name(&thing.by));
    let sharer = div()
        .flex()
        .items_center()
        .max_w_full()
        .gap(px(4.))
        .child(dot)
        .child(name);
    let time = time_label(thing.at_ms, input.now_ms);
    let mut facts = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(6.))
        .gap_y(px(2.))
        .text_size(px(SMALL_TEXT_SIZE))
        .text_color(look.secondary_text)
        .child(thing.kind.clone())
        .child(sharer)
        .child(time);
    if let SharedTarget::PullRequest {
        state, checked_ms, ..
    } = &thing.target
        && let Some(words) = pull_request_state(*state, *checked_ms, input.now_ms)
    {
        let ink = pull_request_ink(*state, look);
        let pill = div()
            .max_w_full()
            .px(px(6.))
            .rounded(px(PILL_RADIUS))
            .bg(ink.wash)
            .text_color(ink.text)
            .child(words);
        facts = facts.child(pill);
    }
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(title)
        .child(facts);
    let mut row = div()
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(CARD_PADDING))
        .py(px(7.))
        .child(icon)
        .child(words);
    if ruled_above {
        row = row.border_t_1().border_color(look.hairline);
    }
    if !opens(&thing.target) {
        return row.into_any_element();
    }
    let veil = look.veil;
    let clicked = thing.clone();
    row.id(element_id("shared", thing.id))
        .cursor_pointer()
        .hover(move |style| style.bg(veil))
        .on_click(cx.listener(move |view, _, _, cx| view.open_shared(&clicked, cx)))
        .into_any_element()
}

fn item_element(item: &LogItem, input: &ActivityInput, cx: &mut Context<WindowView>) -> AnyElement {
    match item {
        LogItem::Note {
            seq,
            at_ms,
            text,
            steps,
        } => {
            let said = long_text(*seq, text, input, cx);
            let mut body = vec![said];
            if let Some(steps) = steps
                && let Some(fold) = fold(steps, input, cx)
            {
                body.push(fold);
            }
            entry(Who::Agent, NOTE_LABEL, *at_ms, body, input)
        }
        LogItem::Unnoted { at_ms, steps } => {
            let mut body = Vec::new();
            if let Some(fold) = fold(steps, input, cx) {
                body.push(fold);
            }
            entry(Who::App, UNNOTED_LABEL, *at_ms, body, input)
        }
        LogItem::Working { at_ms, steps } => {
            let mut body = Vec::new();
            if let Some(newest) = steps.steps.last() {
                let line = step_line(newest);
                body.push(peek(&line.text, input.look));
                if let Some(error) = &line.failed {
                    let failure = failure_line(error, input.look);
                    body.push(failure.into_any_element());
                }
            }
            if let Some(fold) = fold(steps, input, cx) {
                body.push(fold);
            }
            entry(Who::App, WORKING_LABEL, *at_ms, body, input)
        }
        LogItem::Asked { seq, at_ms, text } => {
            let said = long_text(*seq, text, input, cx);
            entry(Who::User, ASKED_LABEL, *at_ms, vec![said], input)
        }
        LogItem::MessageIn {
            seq,
            at_ms,
            from,
            text,
        } => {
            let label = format!("From {}", peer_name(from));
            let said = long_text(*seq, text, input, cx);
            entry(Who::OtherAgent, &label, *at_ms, vec![said], input)
        }
        LogItem::MessageOut {
            seq,
            at_ms,
            to,
            text,
        } => {
            let label = format!("To {}", peer_name(to));
            let said = long_text(*seq, text, input, cx);
            entry(Who::Agent, &label, *at_ms, vec![said], input)
        }
        LogItem::Shared {
            at_ms,
            by,
            thing,
            title,
            ..
        } => {
            let label = shared_label(by);
            let who = Who::of(by);
            let shown = shared_mention(*thing, title, input, cx);
            entry(who, &label, *at_ms, vec![shown], input)
        }
        LogItem::AskedForNote { at_ms, .. } => {
            entry(Who::App, ASKED_FOR_NOTE_LABEL, *at_ms, Vec::new(), input)
        }
        LogItem::BackgroundFinished {
            seq,
            at_ms,
            what,
            failed,
        } => {
            let mut label = BACKGROUND_FINISHED_LABEL;
            if *failed {
                label = BACKGROUND_FAILED_LABEL;
            }
            let said = long_text(*seq, what, input, cx);
            entry(Who::App, label, *at_ms, vec![said], input)
        }
        LogItem::SessionNotice { seq, at_ms, text } => {
            let said = long_text(*seq, text, input, cx);
            entry(Who::App, SESSION_NOTICE_LABEL, *at_ms, vec![said], input)
        }
        LogItem::SessionStarted { at_ms, source, .. } => {
            session_divider(*source, *at_ms, input).into_any_element()
        }
    }
}

/// A line of the log: its author's dot and label with the time, then what it says.
fn entry(
    who: Who,
    label: &str,
    at_ms: u64,
    body: Vec<AnyElement>,
    input: &ActivityInput,
) -> AnyElement {
    let look = input.look;
    let dot = div()
        .flex_none()
        .size(px(AUTHOR_DOT))
        .rounded_full()
        .bg(who.dot(look));
    let name = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .font_weight(FontWeight::MEDIUM)
        .text_color(who.ink(look))
        .child(label.to_string());
    let time_text = time_label(at_ms, input.now_ms);
    let time = div()
        .flex_none()
        .text_color(look.secondary_text)
        .child(time_text);
    let head = div()
        .flex()
        .items_center()
        .gap(px(LABEL_GAP))
        .text_size(px(SMALL_TEXT_SIZE))
        .child(dot)
        .child(name)
        .child(time);
    let mut line = div()
        .flex()
        .flex_col()
        .gap(px(LINE_GAP))
        .py(px(ITEM_PADDING))
        .border_b_1()
        .border_color(look.hairline)
        .child(head);
    if !body.is_empty() {
        let said = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(LINE_GAP))
            .min_w_0()
            .pl(px(BODY_INDENT))
            .children(body);
        line = line.child(said);
    }
    line.into_any_element()
}

// In the normal ink with a mark, never the needs colour, which means "this terminal needs you".
fn failure_line(error: &str, look: &Look) -> Div {
    let mark = div().flex_none().child(FAILED_MARK);
    let mut said = error.to_string();
    if error.trim().is_empty() {
        said = FAILED_WITHOUT_ERROR.to_string();
    }
    let words = div().min_w_0().child(said);
    div()
        .flex()
        .items_start()
        .gap(px(4.))
        .min_w_0()
        .text_color(look.text)
        .child(mark)
        .child(words)
}

fn peek(text: &str, look: &Look) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(look.secondary_text)
        .child(text.to_string())
        .into_any_element()
}

/// A text shown whole, or its start with a button that shows the rest.
fn long_text(
    seq: u64,
    text: &str,
    input: &ActivityInput,
    cx: &mut Context<WindowView>,
) -> AnyElement {
    let Some(cut) = preview(text) else {
        return div().min_w_0().child(text.to_string()).into_any_element();
    };
    let is_open = input.texts_open.contains(&seq);
    let mut shown = cut;
    let mut label = SHOW_ALL;
    if is_open {
        shown = text.to_string();
        label = SHOW_LESS;
    }
    let id = element_id("text", seq);
    let button = aligned_button(id, label, input.look);
    let toggle = button.on_click(cx.listener(move |view, _, _, cx| view.toggle_text(seq, cx)));
    let words = div().min_w_0().child(shown);
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(2.))
        .min_w_0()
        .child(words)
        .child(toggle)
        .into_any_element()
}

/// The button that shows a stretch's steps, and the steps when shown; none when there is nothing to show.
fn fold(
    steps: &Stretch,
    input: &ActivityInput,
    cx: &mut Context<WindowView>,
) -> Option<AnyElement> {
    let nothing_to_show = steps.steps.is_empty() && !steps.earlier_not_loaded;
    if nothing_to_show {
        return None;
    }
    let look = input.look;
    let number = steps.number;
    let is_open = input.folds_open.contains(&number);
    let label = fold_label(steps, is_open);
    let id = element_id("fold", number);
    let button = aligned_button(id, &label, look);
    let toggle = button.on_click(cx.listener(move |view, _, _, cx| view.toggle_fold(number, cx)));
    let mut column = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(2.))
        .w_full()
        .min_w_0()
        .child(toggle);
    if !is_open {
        return Some(column.into_any_element());
    }
    let list = step_list(&steps.steps, look);
    column = column.child(list);
    if steps.earlier_not_loaded {
        let id = element_id("earlier", number);
        let button = aligned_button(id, LOAD_EARLIER, look);
        let earlier = button.on_click(cx.listener(|view, _, _, _| view.show_older()));
        column = column.child(earlier);
    }
    Some(column.into_any_element())
}

fn step_list(steps: &[StretchStep], look: &Look) -> Div {
    let mut list = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .w_full()
        .min_w_0()
        .pl(px(6.))
        .font_family(STEP_FONT)
        .text_size(px(STEP_TEXT_SIZE))
        .text_color(look.secondary_text);
    for line in step_lines(steps) {
        let mut step = div().flex().flex_col().min_w_0().child(line.text);
        if let Some(error) = &line.failed {
            step = step.child(failure_line(error, look));
        }
        list = list.child(step);
    }
    list
}

// The hairlines shrink to nothing before the words wrap.
fn session_divider(source: StartSource, at_ms: u64, input: &ActivityInput) -> Div {
    let look = input.look;
    let time = time_label(at_ms, input.now_ms);
    let text = format!("{} · {time}", session_words(source));
    let words = div().text_center().child(text);
    let rule = || div().flex_1().min_w_0().h(px(1.)).bg(look.hairline);
    div()
        .flex()
        .items_center()
        .gap(px(RULE_GAP))
        .py(px(ITEM_PADDING))
        .border_b_1()
        .border_color(look.hairline)
        .text_size(px(SMALL_TEXT_SIZE))
        .text_color(look.secondary_text)
        .child(rule())
        .child(words)
        .child(rule())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pull_request_reads_as_last_seen_and_shared_shows_the_newest_five_until_asked() {
        let now = 1_749_988_800_000;
        let three_days = 3 * 24 * 60 * MS_PER_MINUTE;
        let checked_at = now - three_days;
        let checked = pull_request_state(PrState::Merged, Some(checked_at), now);
        let seen_then = time_label(checked_at, now);
        let seen_now = time_label(now, now);
        assert_ne!(seen_then, seen_now);
        let expected = format!("Merged, seen {seen_then}");
        assert_eq!(checked, Some(expected));
        assert_eq!(pull_request_state(PrState::Open, None, now), None);

        assert!(!has_more_than_shown(5));
        assert!(has_more_than_shown(6));
    }

    #[test]
    fn a_finished_run_counts_minutes_then_hours_and_is_singular_at_one() {
        let since = 1_000_000;
        let cases = [
            (0, "Finished just now"),
            (MS_PER_MINUTE, "Finished 1 minute ago"),
            (59 * MS_PER_MINUTE, "Finished 59 minutes ago"),
            (60 * MS_PER_MINUTE, "Finished 1 hour ago"),
            (120 * MS_PER_MINUTE, "Finished 2 hours ago"),
        ];
        for (elapsed, expected) in cases {
            let now = since + elapsed;
            assert_eq!(finished_text(since, now), expected, "{elapsed}");
        }
    }
}
