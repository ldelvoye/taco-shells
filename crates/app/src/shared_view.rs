//! A shared thing opened in the middle, in place of the terminal: its drawing, with what it shows in `content` and a picture's size and theming in `picture`.

mod content;
mod picture;

use std::path::Path;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use taco_protocol::SharedThing;

use crate::look::{FONT_FAMILY, Look, SMALL_TEXT_SIZE, TEXT_SIZE, TITLE_BAR_HEIGHT};
use crate::parts::{back_button, bordered_button};
use crate::picture_place::Extent;
use crate::picture_view::{PictureShown, picture_view};
use crate::window::WindowView;
use content::SHOWN_CHARACTERS;

pub use content::{Content, OpenedThing, body_content, file_content, is_image, opens};
pub use picture::{Picture, rethemed};

const BODY_FONT: &str = "Menlo";
const BODY_TEXT_SIZE: f32 = 12.;
pub(crate) const BODY_PADDING: f32 = 20.;
const HEADER_GAP: f32 = 8.;
const SCROLL_ID: &str = "shared-view-scroll";
const BACK_ID: &str = "shared-view-back";
const REVEAL_ID: &str = "shared-view-reveal";
const REVEAL_LABEL: &str = "Show in Finder";
const LOADING: &str = "Loading…";
const NOT_HTTPS: &str = "Only https links open from here.";

/// The room a picture has when opened in a middle of this size: what the header and the padding leave.
pub fn picture_room(middle: Extent) -> Extent {
    let padding = BODY_PADDING * 2.;
    let inside_width = middle.width - padding;
    let inside_height = middle.height - TITLE_BAR_HEIGHT - padding;
    let width = inside_width.max(0.);
    let height = inside_height.max(0.);
    Extent { width, height }
}

pub fn shared_view(
    opened: &OpenedThing,
    picture: &PictureShown,
    look: &Look,
    cx: &mut Context<WindowView>,
) -> Div {
    let header = header(&opened.thing, look, cx);
    let body = body(&opened.content, picture, look, cx);
    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(look.panels)
        .text_color(look.text)
        .font_family(FONT_FAMILY)
        .text_size(px(TEXT_SIZE))
        .child(header)
        .child(body)
}

fn header(thing: &SharedThing, look: &Look, cx: &mut Context<WindowView>) -> Div {
    let back =
        back_button(BACK_ID, look).on_click(cx.listener(|view, _, _, cx| view.close_opened(cx)));
    let kind = div()
        .flex_none()
        .text_size(px(SMALL_TEXT_SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(look.secondary_text)
        .child(thing.kind.to_uppercase());
    let title = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .font_weight(FontWeight::SEMIBOLD)
        .child(thing.title.clone());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(HEADER_GAP))
        .h(px(TITLE_BAR_HEIGHT))
        .pl(px(8.))
        .pr(px(12.))
        .border_b_1()
        .border_color(look.hairline)
        .child(back)
        .child(kind)
        .child(title)
}

fn body(
    content: &Content,
    picture_shown: &PictureShown,
    look: &Look,
    cx: &mut Context<WindowView>,
) -> AnyElement {
    let scroll = div()
        .id(SCROLL_ID)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(BODY_PADDING));
    match content {
        Content::Loading => scroll.child(quiet(LOADING, look)).into_any_element(),
        Content::Text { shown, cut } => {
            let words = div()
                .font_family(BODY_FONT)
                .text_size(px(BODY_TEXT_SIZE))
                .child(shown.clone());
            let mut column = div().flex().flex_col().gap(px(10.)).child(words);
            if *cut {
                let note = format!("Showing the first {SHOWN_CHARACTERS} characters.");
                column = column.child(quiet(&note, look));
            }
            scroll.child(column).into_any_element()
        }
        Content::Image(picture) => picture_view(picture, picture_shown, cx),
        Content::Reveal { path, reason } => {
            let place = path_line(&path.to_string_lossy());
            let why = quiet(reason, look);
            let button = reveal_button(path, look, cx);
            let column = div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(place)
                .child(why)
                .child(button);
            scroll.child(column).into_any_element()
        }
        Content::Gone(reason) => scroll.child(quiet(reason, look)).into_any_element(),
        Content::Address(url) => {
            let place = path_line(url);
            let why = quiet(NOT_HTTPS, look);
            let column = div().flex().flex_col().gap(px(10.)).child(place).child(why);
            scroll.child(column).into_any_element()
        }
    }
}

fn quiet(text: &str, look: &Look) -> Div {
    div()
        .text_color(look.secondary_text)
        .child(text.to_string())
}

fn path_line(text: &str) -> Div {
    div()
        .min_w_0()
        .font_family(BODY_FONT)
        .text_size(px(BODY_TEXT_SIZE))
        .child(text.to_string())
}

fn reveal_button(path: &Path, look: &Look, cx: &mut Context<WindowView>) -> impl IntoElement {
    let revealed = path.to_path_buf();
    bordered_button(REVEAL_ID, REVEAL_LABEL, look)
        .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&revealed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_is_the_middle_less_the_header_and_the_padding() {
        let middle = Extent {
            width: 1000.,
            height: 700.,
        };
        let room = Extent {
            width: 960.,
            height: 622.,
        };
        assert_eq!(picture_room(middle), room);

        let tiny = Extent {
            width: 30.,
            height: 50.,
        };
        let nothing = Extent {
            width: 0.,
            height: 0.,
        };
        assert_eq!(picture_room(tiny), nothing);
    }
}
