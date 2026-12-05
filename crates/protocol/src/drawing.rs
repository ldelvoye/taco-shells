/// The width in points given to an agent when the room is not known.
pub const DEFAULT_ROOM_WIDTH: f32 = 1100.0;

const SERIES_MEANING: &str = "a category that is neither good nor bad";
const TINT_MEANING: &str = "the light fill that goes with series-N";

/// The names an agent may write as `{{name}}` in a picture: the plugin tells them to an agent, and the window fills each one in.
pub const DRAW_COLOURS: [DrawColour; 21] = [
    colour(
        "ground",
        "what the picture sits on; for a halo behind text, never a background",
    ),
    colour("text", "main text and strong lines"),
    colour("secondary", "quiet text, captions and quiet lines"),
    colour("hairline", "frames and dividers"),
    colour("card", "the fill of a box above the ground"),
    colour("veil", "a light wash for a region or a band"),
    colour("needs", "the problem"),
    colour("done", "the good outcome"),
    colour("working", "in progress"),
    colour("series-1", SERIES_MEANING),
    colour("series-2", SERIES_MEANING),
    colour("series-3", SERIES_MEANING),
    colour("series-4", SERIES_MEANING),
    colour("series-5", SERIES_MEANING),
    colour("series-6", SERIES_MEANING),
    colour("series-1-tint", TINT_MEANING),
    colour("series-2-tint", TINT_MEANING),
    colour("series-3-tint", TINT_MEANING),
    colour("series-4-tint", TINT_MEANING),
    colour("series-5-tint", TINT_MEANING),
    colour("series-6-tint", TINT_MEANING),
];

/// A colour an agent may name in a picture, and what it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawColour {
    pub name: &'static str,
    pub meaning: &'static str,
}

const fn colour(name: &'static str, meaning: &'static str) -> DrawColour {
    DrawColour { name, meaning }
}
