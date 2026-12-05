//! A shared picture: its own size, and its colour names filled in for a theme.

use std::io::Cursor;
use std::sync::Arc;

use gpui::{Image, ImageFormat};

use crate::look::Look;
use crate::picture_colours::{filled_in, names_colours};
use crate::picture_place::Extent;

const GZIP_START: [u8; 2] = [0x1f, 0x8b];

/// A picture as read: its bytes, and its own size in points (one pixel is one point for a picture made of pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub image: Arc<Image>,
    pub own: Extent,
    /// An SVG's text with its colour names still in it, kept to fill in again when the theme changes.
    pub themed: Option<Arc<str>>,
}

pub(super) fn picture_of(format: ImageFormat, bytes: Vec<u8>, look: &Look) -> Option<Picture> {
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

#[cfg(test)]
mod tests {
    use std::fs;

    use taco_settings::Appearance;

    use super::*;
    use crate::picture_colours::colour_of;
    use crate::shared_view::{Content, file_content};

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
