use gpui::{Hsla, Rgba};
use taco_protocol::DRAW_COLOURS;

use crate::look::Look;

const SERIES_PREFIX: &str = "series-";
const TINT_SUFFIX: &str = "-tint";
const OPEN: &str = "{{";
const CLOSE: &str = "}}";

/// Whether the text names at least one colour from the list.
pub fn names_colours(svg: &str) -> bool {
    let mut rest = svg;
    while let Some(at) = rest.find(OPEN) {
        let from_open = &rest[at..];
        if listed_name_at(from_open).is_some() {
            return true;
        }
        rest = &from_open[1..];
    }
    false
}

/// The SVG with every listed name replaced by its value in this look.
pub fn filled_in(svg: &str, look: &Look) -> String {
    let mut filled = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(OPEN) {
        let (before, from_open) = rest.split_at(at);
        filled.push_str(before);
        let name = listed_name_at(from_open);
        let value = name.and_then(|name| colour_of(name, look));
        let (Some(name), Some(value)) = (name, value) else {
            filled.push('{');
            rest = &from_open[1..];
            continue;
        };
        filled.push_str(&value);
        let written = OPEN.len() + name.len() + CLOSE.len();
        rest = &from_open[written..];
    }
    filled.push_str(rest);
    filled
}

fn listed_name_at(from_open: &str) -> Option<&str> {
    let inside = from_open.strip_prefix(OPEN)?;
    let name_end = inside.find(|character: char| !is_name_character(character))?;
    let (name, after) = inside.split_at(name_end);
    if !after.starts_with(CLOSE) || !is_listed(name) {
        return None;
    }
    Some(name)
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
}

pub fn colour_of(name: &str, look: &Look) -> Option<String> {
    if !is_listed(name) {
        return None;
    }
    let colour = named_colour(name, look)?;
    let value = hex_over(colour, look.panels);
    Some(value)
}

fn is_listed(name: &str) -> bool {
    let mut listed = DRAW_COLOURS.iter();
    listed.any(|colour| colour.name == name)
}

fn named_colour(name: &str, look: &Look) -> Option<Hsla> {
    let colour = match name {
        "ground" => look.panels,
        "text" => look.text,
        "secondary" => look.secondary_text,
        "hairline" => look.hairline,
        "card" => look.selected_card,
        "veil" => look.veil,
        "needs" => look.needs,
        "done" => look.done_text,
        "working" => look.working_text,
        _ => return series_colour(name, look),
    };
    Some(colour)
}

fn series_colour(name: &str, look: &Look) -> Option<Hsla> {
    let rest = name.strip_prefix(SERIES_PREFIX)?;
    let mut number = rest;
    let mut tinted = false;
    if let Some(untinted) = rest.strip_suffix(TINT_SUFFIX) {
        number = untinted;
        tinted = true;
    }
    let place: usize = number.parse().ok()?;
    let index = place.checked_sub(1)?;
    let ink = look.group_ink(index);
    if tinted {
        return Some(look.tint(ink));
    }
    Some(ink)
}

// Blended onto the ground, so a wash comes out opaque whatever the SVG reader does with transparency.
fn hex_over(colour: Hsla, ground: Hsla) -> String {
    let top = Rgba::from(colour);
    let under = Rgba::from(ground);
    let red = blended_channel(top.r, under.r, top.a);
    let green = blended_channel(top.g, under.g, top.a);
    let blue = blended_channel(top.b, under.b, top.a);
    format!("#{red:02X}{green:02X}{blue:02X}")
}

fn blended_channel(colour: f32, ground: f32, alpha: f32) -> u8 {
    let colour = colour * 255.;
    let ground = ground * 255.;
    let blended = ground + (colour - ground) * alpha;
    let rounded = blended.round();
    rounded.clamp(0., 255.) as u8
}

#[cfg(test)]
mod tests {
    use taco_protocol::Rgb;
    use taco_settings::{Appearance, palette_for};

    use super::*;

    fn palette_hex(colour: Rgb) -> String {
        format!("#{:02X}{:02X}{:02X}", colour.r, colour.g, colour.b)
    }

    #[test]
    fn every_colour_an_agent_may_name_has_a_value_in_both_themes() {
        let light = Look::new(Appearance::Light);
        let dark = Look::new(Appearance::Dark);
        for look in [&light, &dark] {
            for listed in DRAW_COLOURS {
                let value = colour_of(listed.name, look);
                assert!(value.is_some(), "{} has no value", listed.name);
            }
        }
    }

    #[test]
    fn a_name_takes_the_window_colour_of_its_role() {
        let palette = palette_for(Appearance::Light);
        let light = Look::new(Appearance::Light);
        let value = |name: &str| colour_of(name, &light).unwrap();

        assert_eq!(value("ground"), palette_hex(palette.window.panels));
        assert_eq!(value("needs"), palette_hex(palette.window.needs));
        assert_ne!(value("done"), value("needs"));
        assert_ne!(value("working"), value("done"));

        let first_group = light.group_ink(0);
        let last_group = light.group_ink(5);
        assert_eq!(value("series-1"), hex_over(first_group, light.panels));
        assert_eq!(value("series-6"), hex_over(last_group, light.panels));
        assert_ne!(value("series-1"), value("series-6"));
    }

    #[test]
    fn a_wash_is_its_own_opaque_colour_between_the_two_it_mixes() {
        let light = Look::new(Appearance::Light);
        let value = |name: &str| colour_of(name, &light).unwrap();
        assert_ne!(value("veil"), value("ground"));
        assert_ne!(value("veil"), value("text"));
        assert_ne!(value("series-2-tint"), value("ground"));
        assert_ne!(value("series-2-tint"), value("series-2"));
    }

    #[test]
    fn only_listed_names_are_filled_in() {
        let light = Look::new(Appearance::Light);
        let svg = r#"<rect fill="{{text}}" stroke="{{txt}}"/><text>{{ value }} {{text} {{text x}} {{series-2-tint}}</text>"#;
        let text = colour_of("text", &light).unwrap();
        let tint = colour_of("series-2-tint", &light).unwrap();
        let expected = format!(
            r#"<rect fill="{text}" stroke="{{{{txt}}}}"/><text>{{{{ value }}}} {{{{text}} {{{{text x}}}} {tint}</text>"#
        );
        assert_eq!(filled_in(svg, &light), expected);

        assert!(names_colours(svg));
        let logo = include_str!("../../../branding/icons/taco-shells.svg");
        assert!(!names_colours(logo));
    }
}
