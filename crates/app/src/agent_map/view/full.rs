use gpui::{
    Context, Div, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, px, relative,
};

use super::{MapInput, map_view};
use crate::look::{Look, TITLE_BAR_HEIGHT};
use crate::parts::back_button;
use crate::window::WindowView;

const BACK_ID: &str = "agent-map-full-back";
const TITLE: &str = "Agent map";
const SUBTITLE: &str = "Every agent in this window, for the life of each session";
const HEADER_GAP: f32 = 8.0;
const HEADER_PADDING_LEFT: f32 = 8.0;
const HEADER_PADDING_RIGHT: f32 = 12.0;
const MAP_MARGIN: f32 = 12.0;

/// The map in the middle, in place of the terminal, under a header with the way back.
pub(crate) fn full_view(input: &MapInput, cx: &mut Context<WindowView>) -> Div {
    let look = input.look;
    let header = header(look, cx);
    let height = relative(1.0).into();
    let map = map_view(input, height, cx);
    let area = div().flex_1().min_h_0().p(px(MAP_MARGIN)).child(map);
    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(look.panels)
        .text_color(look.text)
        .child(header)
        .child(area)
}

fn header(look: &Look, cx: &mut Context<WindowView>) -> Div {
    let back =
        back_button(BACK_ID, look).on_click(cx.listener(|view, _, _, cx| view.close_full_map(cx)));
    let title = div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .child(TITLE);
    let subtitle = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(look.secondary_text)
        .child(SUBTITLE);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(HEADER_GAP))
        .h(px(TITLE_BAR_HEIGHT))
        .pl(px(HEADER_PADDING_LEFT))
        .pr(px(HEADER_PADDING_RIGHT))
        .border_b_1()
        .border_color(look.hairline)
        .child(back)
        .child(title)
        .child(subtitle)
}
