//! What a shared thing shows: its file or text, read off the main thread and only as much as is shown.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use gpui::ImageFormat;
use taco_protocol::{SharedTarget, SharedThing, TerminalId};

use super::picture::{Picture, picture_of};
use crate::look::Look;

const MAX_TEXT_BYTES: u64 = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const SNIFFED_BYTES: usize = 8 * 1024;
/// A text past this is cut where it is drawn; laying out a whole megabyte would stall every frame.
pub(super) const SHOWN_CHARACTERS: usize = 100_000;
const TAB_COLUMNS: usize = 4;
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

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::os::unix::fs::PermissionsExt;

    use taco_settings::Appearance;

    use super::*;
    use crate::picture_place::Extent;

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
        let refused_picture = Content::Reveal {
            path: PathBuf::from(at("logo.PNG")),
            reason: TOO_LARGE_IMAGE.to_string(),
        };
        assert_eq!(too_large_picture, refused_picture);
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
        // A 10 by 10 SVG, gzipped: it would draw if it were unpacked.
        let gzipped_svg: [u8; 79] = [
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xb3, 0x29, 0x2e, 0x4b,
            0x57, 0xa8, 0xc8, 0xcd, 0xc9, 0x2b, 0xb6, 0x55, 0xca, 0x28, 0x29, 0x29, 0xb0, 0xd2,
            0xd7, 0x2f, 0x2f, 0x2f, 0xd7, 0x2b, 0x37, 0xd6, 0xcb, 0x2f, 0x4a, 0xd7, 0x37, 0x32,
            0x30, 0x30, 0xd0, 0x07, 0xaa, 0x50, 0x52, 0x28, 0xcf, 0x4c, 0x29, 0xc9, 0xb0, 0x55,
            0x32, 0x34, 0x50, 0x52, 0xc8, 0x48, 0xcd, 0x4c, 0xcf, 0x28, 0x01, 0xb3, 0xf5, 0xed,
            0x00, 0xb8, 0xf1, 0x6a, 0x2e, 0x40, 0x00, 0x00, 0x00,
        ];
        let cases: [(&str, &[u8]); 3] = [
            ("text.png", b"not a picture"),
            (
                "empty.svg",
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#,
            ),
            ("gzipped.svg", &gzipped_svg),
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
}
