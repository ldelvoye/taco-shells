//! A shared thing opened in the middle, in place of the terminal: what it shows, read off the main thread, and its drawing.

use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use taco_protocol::{SharedTarget, SharedThing, TerminalId};

use crate::look::{FONT_FAMILY, Look, SMALL_TEXT_SIZE, TEXT_SIZE, TITLE_BAR_HEIGHT};
use crate::parts::{back_button, bordered_button};
use crate::picture_colours::{filled_in, names_colours};
use crate::picture_place::Extent;
use crate::picture_view::{PictureShown, picture_buttons, picture_view};
use crate::window::WindowView;

const MAX_TEXT_BYTES: u64 = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const SNIFFED_BYTES: usize = 8 * 1024;
const GZIP_START: [u8; 2] = [0x1f, 0x8b];
/// A text past this is cut where it is drawn; laying out a whole megabyte would stall every frame.
const SHOWN_CHARACTERS: usize = 100_000;
const TAB_COLUMNS: usize = 4;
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
const NO_LONGER_KEPT: &str = "This is no longer kept.";
const NOT_REGULAR: &str = "Not a regular file, so it is not read.";
const TOO_LARGE_TEXT: &str = "Over 1 MB, so it is not shown here.";
const TOO_LARGE_IMAGE: &str = "Over 20 MB, so it is not drawn here.";
const NOT_TEXT: &str = "Not text, so it is not shown here.";
const UNREADABLE: &str = "It could not be read.";
const NOT_DRAWABLE: &str = "It could not be drawn.";

/// A shared thing shown in the middle, for the terminal whose log it came from.
pub struct OpenedThing {
    pub terminal: TerminalId,
    /// As it was when clicked, so it stays readable after it leaves Shared.
    pub thing: SharedThing,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Loading,
    /// The text as drawn, and whether it was cut to fit.
    Text {
        shown: String,
        cut: bool,
    },
    /// Drawn from the bytes this app read, never by opening the path again.
    Image(Picture),
    /// Shown only by its path, with a way to find it in the Finder.
    Reveal {
        path: PathBuf,
        reason: String,
    },
    /// Not there, or no longer kept.
    Gone(String),
    /// An address that is not opened from here.
    Address(String),
}

/// A picture as read: its bytes, and its own size in points (one pixel is one point for a picture made of pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub image: Arc<Image>,
    pub own: Extent,
    /// An SVG's text with its colour names still in it, kept to fill in again when the theme changes.
    pub themed: Option<Arc<str>>,
}

/// Whether a click opens the thing; a pull request seen with no link has nothing to open.
pub fn opens(target: &SharedTarget) -> bool {
    !matches!(target, SharedTarget::PullRequest { url: None, .. })
}

pub fn is_image(path: &str) -> bool {
    let format = image_format(path);
    format.is_some()
}

fn image_format(path: &str) -> Option<ImageFormat> {
    let (_, extension) = path.rsplit_once('.')?;
    let lowered = extension.to_ascii_lowercase();
    match lowered.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "svg" => Some(ImageFormat::Svg),
        _ => None,
    }
}

// Opened without blocking and checked again on the handle, so a path swapped for a pipe after the check is not read.
fn read_regular(candidate: &Path, limit: u64) -> Result<Vec<u8>, &'static str> {
    let opening = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(candidate);
    let Ok(file) = opening else {
        return Err(UNREADABLE);
    };
    let Ok(held) = file.metadata() else {
        return Err(UNREADABLE);
    };
    if !held.is_file() {
        return Err(NOT_REGULAR);
    }
    let mut bytes = Vec::new();
    let mut limited = file.take(limit);
    if limited.read_to_end(&mut bytes).is_err() {
        return Err(UNREADABLE);
    }
    Ok(bytes)
}

/// What a shared file shows as; only a regular file is read, and no more than it would show.
pub fn file_content(path: &str, look: &Look) -> Content {
    let candidate = Path::new(path);
    let not_found = Content::Gone(format!("Not found at {path}"));
    if !candidate.is_absolute() {
        return not_found;
    }
    let Ok(metadata) = fs::metadata(candidate) else {
        return not_found;
    };
    let shown_path = candidate.to_path_buf();
    if !metadata.is_file() {
        return reveal(shown_path, NOT_REGULAR);
    }
    if let Some(format) = image_format(path) {
        if metadata.len() > MAX_IMAGE_BYTES {
            return reveal(shown_path, TOO_LARGE_IMAGE);
        }
        let read = read_regular(candidate, MAX_IMAGE_BYTES);
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(reason) => return reveal(shown_path, reason),
        };
        let Some(picture) = picture_of(format, bytes, look) else {
            return reveal(shown_path, NOT_DRAWABLE);
        };
        return Content::Image(picture);
    }
    if metadata.len() > MAX_TEXT_BYTES {
        return reveal(shown_path, TOO_LARGE_TEXT);
    }
    let read = read_regular(candidate, MAX_TEXT_BYTES);
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(reason) => return reveal(shown_path, reason),
    };
    let sniffed_length = bytes.len().min(SNIFFED_BYTES);
    let sniffed = &bytes[..sniffed_length];
    if sniffed.contains(&0) {
        return reveal(shown_path, NOT_TEXT);
    }
    match String::from_utf8(bytes) {
        Ok(text) => text_content(text),
        Err(_) => reveal(shown_path, NOT_TEXT),
    }
}

/// A text body the workspace sent, or none when the thing is gone.
pub fn body_content(body: Option<String>) -> Content {
    match body {
        Some(text) => text_content(text),
        None => Content::Gone(NO_LONGER_KEPT.to_string()),
    }
}

fn picture_of(format: ImageFormat, bytes: Vec<u8>, look: &Look) -> Option<Picture> {
    let themed = themed_text(format, &bytes);
    let Some(themed) = themed else {
        let own = own_extent(format, &bytes)?;
        let image = Image::from_bytes(format, bytes);
        return Some(Picture {
            image: Arc::new(image),
            own,
            themed: None,
        });
    };
    let image = filled_image(&themed, look);
    let own = own_extent(format, &image.bytes)?;
    Some(Picture {
        image: Arc::new(image),
        own,
        themed: Some(themed),
    })
}

fn themed_text(format: ImageFormat, bytes: &[u8]) -> Option<Arc<str>> {
    if format != ImageFormat::Svg {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !names_colours(text) {
        return None;
    }
    Some(Arc::from(text))
}

fn filled_image(themed: &str, look: &Look) -> Image {
    let filled = filled_in(themed, look);
    let bytes = filled.into_bytes();
    Image::from_bytes(ImageFormat::Svg, bytes)
}

/// The room a picture has when opened in a middle of this size: what the header and the padding leave.
pub fn picture_room(middle: Extent) -> Extent {
    let padding = BODY_PADDING * 2.;
    let inside_width = middle.width - padding;
    let inside_height = middle.height - TITLE_BAR_HEIGHT - padding;
    let width = inside_width.max(0.);
    let height = inside_height.max(0.);
    Extent { width, height }
}

pub fn rethemed(picture: &Picture, look: &Look) -> Option<Picture> {
    let themed = picture.themed.clone()?;
    let image = filled_image(&themed, look);
    Some(Picture {
        image: Arc::new(image),
        own: picture.own,
        themed: Some(themed),
    })
}

fn own_extent(format: ImageFormat, bytes: &[u8]) -> Option<Extent> {
    let (width, height) = match format {
        ImageFormat::Svg => svg_size(bytes)?,
        _ => pixel_size(format, bytes)?,
    };
    if width <= 0. || height <= 0. {
        return None;
    }
    Some(Extent { width, height })
}

fn svg_size(bytes: &[u8]) -> Option<(f32, f32)> {
    // A gzipped SVG is unpacked with no limit, so a small file could fill the memory.
    if bytes.starts_with(&GZIP_START) {
        return None;
    }
    let options = usvg::Options::default();
    let parsed = usvg::Tree::from_data(bytes, &options);
    let tree = parsed.ok()?;
    let size = tree.size();
    Some((size.width(), size.height()))
}

fn pixel_size(format: ImageFormat, bytes: &[u8]) -> Option<(f32, f32)> {
    let decoder_format = match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
        _ => return None,
    };
    let reader = image::ImageReader::with_format(Cursor::new(bytes), decoder_format);
    // Only the header is read: a file cut short after it passes here and draws blank.
    let header = reader.into_dimensions();
    let (width, height) = header.ok()?;
    Some((width as f32, height as f32))
}

fn reveal(path: PathBuf, reason: &str) -> Content {
    let reason = reason.to_string();
    Content::Reveal { path, reason }
}

// Cut and tabs expanded once, when the text arrives, rather than on every frame it is drawn.
fn text_content(arrived: String) -> Content {
    let mut whole = with_tabs_expanded(arrived);
    let cut_at = whole.char_indices().nth(SHOWN_CHARACTERS);
    let Some((at, _)) = cut_at else {
        return Content::Text {
            shown: whole,
            cut: false,
        };
    };
    whole.truncate(at);
    Content::Text {
        shown: whole,
        cut: true,
    }
}

// A tab drawn as a tab costs a frame its budget at a hundred thousand of them; spaces to the next stop cost nothing.
fn with_tabs_expanded(text: String) -> String {
    if !text.contains('\t') {
        return text;
    }
    let mut expanded = String::with_capacity(text.len());
    let mut column = 0;
    for character in text.chars() {
        if character == '\t' {
            let to_next_stop = TAB_COLUMNS - column % TAB_COLUMNS;
            let spaces = " ".repeat(to_next_stop);
            expanded.push_str(&spaces);
            column += to_next_stop;
            continue;
        }
        expanded.push(character);
        column += 1;
        if character == '\n' {
            column = 0;
        }
    }
    expanded
}

pub fn shared_view(
    opened: &OpenedThing,
    picture: &PictureShown,
    look: &Look,
    cx: &mut Context<WindowView>,
) -> Div {
    let mut header = header(&opened.thing, look, cx);
    if matches!(opened.content, Content::Image(_)) {
        let buttons = picture_buttons(look, cx);
        header = header.child(buttons);
    }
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
    shown: &PictureShown,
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
        Content::Image(picture) => picture_view(picture, shown, cx),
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
    use std::os::unix::fs::PermissionsExt;

    use taco_settings::Appearance;

    use super::*;
    use crate::picture_colours::colour_of;

    #[test]
    fn an_image_is_known_by_its_extension_in_any_case() {
        assert!(is_image("/Users/me/view-check/logo-after.PNG"));
        assert!(!is_image("/Users/me/PLAN-sigkill.md"));
        assert!(!is_image("/Users/me/pictures.png/notes"));
    }

    #[test]
    fn a_tab_becomes_spaces_to_the_next_stop_of_four_counted_from_its_line() {
        let cases = [
            ("a\tb", "a   b"),
            ("\tx", "    x"),
            ("abcd\te", "abcd    e"),
            ("ab\n\tc", "ab\n    c"),
            ("no tabs", "no tabs"),
        ];
        for (arrived, shown) in cases {
            let expanded = with_tabs_expanded(arrived.to_string());
            assert_eq!(expanded, shown, "{arrived:?}");
        }
    }

    #[test]
    fn a_long_text_is_cut_once_with_a_note_and_a_missing_body_reads_as_gone() {
        let at_the_limit = "é".repeat(SHOWN_CHARACTERS);
        let whole = text_content(at_the_limit.clone());
        let kept = Content::Text {
            shown: at_the_limit.clone(),
            cut: false,
        };
        assert_eq!(whole, kept);

        let past_the_limit = at_the_limit.clone() + "é";
        let cut = text_content(past_the_limit);
        let expected = Content::Text {
            shown: at_the_limit,
            cut: true,
        };
        assert_eq!(cut, expected);

        let gone = Content::Gone(NO_LONGER_KEPT.to_string());
        assert_eq!(body_content(None), gone);
    }

    #[test]
    fn a_shared_file_is_read_only_when_it_is_a_regular_text_file_small_enough_to_show() {
        let folder = std::env::temp_dir().join(format!("taco-shared-view-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let at = |name: &str| folder.join(name).to_string_lossy().into_owned();
        let look = Look::new(Appearance::Light);

        fs::write(at("plan.md"), "# Plan\n").unwrap();
        let plan = Content::Text {
            shown: "# Plan\n".to_string(),
            cut: false,
        };
        assert_eq!(file_content(&at("plan.md"), &look), plan);

        fs::write(at("binary.bin"), [b'a', 0, b'b']).unwrap();
        let binary = file_content(&at("binary.bin"), &look);
        assert!(matches!(binary, Content::Reveal { .. }), "{binary:?}");

        let over_a_megabyte = vec![b'a'; MAX_TEXT_BYTES as usize + 1];
        fs::write(at("large.log"), over_a_megabyte).unwrap();
        let too_large = file_content(&at("large.log"), &look);
        let refused = Content::Reveal {
            path: PathBuf::from(at("large.log")),
            reason: TOO_LARGE_TEXT.to_string(),
        };
        assert_eq!(too_large, refused);

        let picture = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(at("logo.PNG"))
            .unwrap();
        picture.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        let too_large_picture = file_content(&at("logo.PNG"), &look);
        assert!(
            matches!(too_large_picture, Content::Reveal { .. }),
            "{too_large_picture:?}"
        );
        let logo = image::RgbaImage::new(3, 2);
        let mut encoded = Cursor::new(Vec::new());
        logo.write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        fs::write(at("logo.PNG"), encoded.into_inner()).unwrap();
        picture.set_len(MAX_TEXT_BYTES + 1).unwrap();
        let Content::Image(read) = file_content(&at("logo.PNG"), &look) else {
            panic!("logo.PNG did not open as an image");
        };
        assert_eq!(read.image.format, ImageFormat::Png);
        assert_eq!(read.image.bytes.len() as u64, MAX_TEXT_BYTES + 1);
        let in_its_file = Extent {
            width: 3.,
            height: 2.,
        };
        assert_eq!(read.own, in_its_file);

        fs::write(at("private.png"), "secret").unwrap();
        fs::set_permissions(at("private.png"), fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable_picture = file_content(&at("private.png"), &look);
        let not_drawn = Content::Reveal {
            path: PathBuf::from(at("private.png")),
            reason: UNREADABLE.to_string(),
        };
        assert_eq!(unreadable_picture, not_drawn);
        fs::set_permissions(at("private.png"), fs::Permissions::from_mode(0o600)).unwrap();

        fs::write(at("private.md"), "secret").unwrap();
        fs::set_permissions(at("private.md"), fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = file_content(&at("private.md"), &look);
        let expected = Content::Reveal {
            path: PathBuf::from(at("private.md")),
            reason: UNREADABLE.to_string(),
        };
        assert_eq!(unreadable, expected);
        fs::set_permissions(at("private.md"), fs::Permissions::from_mode(0o600)).unwrap();

        let not_regular = file_content(&folder.to_string_lossy(), &look);
        assert!(
            matches!(not_regular, Content::Reveal { .. }),
            "{not_regular:?}"
        );
        assert!(matches!(
            file_content(&at("missing.md"), &look),
            Content::Gone(_)
        ));
        // The test runs in the crate's folder, where this relative path does exist.
        assert!(matches!(
            file_content("Cargo.toml", &look),
            Content::Gone(_)
        ));

        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_picture_that_cannot_be_drawn_is_shown_by_its_path() {
        let folder =
            std::env::temp_dir().join(format!("taco-shared-picture-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let cases: [(&str, &[u8]); 3] = [
            ("text.png", b"not a picture"),
            (
                "empty.svg",
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#,
            ),
            ("gzipped.svg", &[0x1f, 0x8b, 0x08, 0x00]),
        ];
        let look = Look::new(Appearance::Light);
        for (name, held) in cases {
            let path = folder.join(name);
            fs::write(&path, held).unwrap();
            let shown = file_content(&path.to_string_lossy(), &look);
            let by_its_path = Content::Reveal {
                path,
                reason: NOT_DRAWABLE.to_string(),
            };
            assert_eq!(shown, by_its_path, "{name}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    fn themed_file(name: &str, held: &str) -> String {
        let folder = std::env::temp_dir().join(format!("taco-themed-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, held).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn opened_picture(content: Content) -> Picture {
        let Content::Image(picture) = content else {
            panic!("not opened as a picture: {content:?}");
        };
        picture
    }

    #[test]
    fn an_svg_that_names_no_colour_keeps_its_bytes() {
        let light = Look::new(Appearance::Light);
        let logo = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../branding/icons/taco-shells.svg"
        );
        let misspelled = themed_file(
            "misspelled.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="{{txt}}"/></svg>"#,
        );
        for path in [logo, misspelled.as_str()] {
            let content = file_content(path, &light);
            let picture = opened_picture(content);
            assert_eq!(picture.themed, None, "{path}");
            let held = fs::read(path).unwrap();
            assert_eq!(picture.image.bytes, held, "{path}");
        }
    }

    #[test]
    fn a_themed_picture_is_filled_in_for_the_look_it_is_read_with() {
        let dark = Look::new(Appearance::Dark);
        let path = themed_file(
            "themed.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 20"><rect width="30" height="20" fill="{{text}}"/></svg>"#,
        );
        let content = file_content(&path, &dark);
        let picture = opened_picture(content);
        let drawn = String::from_utf8(picture.image.bytes.clone()).unwrap();
        let dark_text = colour_of("text", &dark).unwrap();
        assert!(drawn.contains(&dark_text), "{drawn}");
        assert!(!drawn.contains("{{"), "{drawn}");
        let own = Extent {
            width: 30.,
            height: 20.,
        };
        assert_eq!(picture.own, own);
    }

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

    #[test]
    fn a_theme_change_recolours_a_themed_picture_and_no_other() {
        let light = Look::new(Appearance::Light);
        let dark = Look::new(Appearance::Dark);
        let path = themed_file(
            "retheme.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 20"><text fill="{{needs}}">x</text></svg>"#,
        );
        let content = file_content(&path, &light);
        let opened = opened_picture(content);

        let recoloured = rethemed(&opened, &dark).unwrap();
        let drawn = String::from_utf8(recoloured.image.bytes.clone()).unwrap();
        let dark_needs = colour_of("needs", &dark).unwrap();
        assert!(drawn.contains(&dark_needs), "{drawn}");
        assert_eq!(recoloured.own, opened.own);
        assert_eq!(recoloured.themed, opened.themed);

        let logo = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../branding/icons/taco-shells.svg"
        );
        let plain_content = file_content(logo, &light);
        let plain = opened_picture(plain_content);
        assert_eq!(rethemed(&plain, &dark), None);
    }
}
