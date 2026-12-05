use serde::{Deserialize, Serialize};

use crate::agent_map::{MapSubagent, MapTalk};
use crate::rows::RowState;

/// What an agent asks of the window, most of it about the map. Every action but `Look`, `Hover` and `PictureRoom` changes the user's own view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum MapAsk {
    /// What the map draws.
    Look,
    /// Above 1 zooms in, below 1 zooms out, about the middle of the map.
    Zoom { factor: f32 },
    /// Moves what is drawn by this many points on screen: positive is right and down.
    Move { dx: f32, dy: f32 },
    /// Centres the thing with this id.
    Focus { target: String },
    /// Fits every agent.
    Fit,
    /// Opens or closes the full view in the middle.
    Full { open: bool },
    /// What the tooltip of the thing with this id says.
    Hover { target: String },
    /// The room a picture opened from Shared has, for the `draw` tool.
    PictureRoom,
}

/// The body of a post to `routes::AGENT_MAP`, with the process ids from the plugin's parent up to the terminal's shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapAskBody {
    pub pids: Vec<u32>,
    pub ask: MapAsk,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapAnswer {
    Look(MapLook),
    Hover(MapHover),
    /// Why nothing was done, in words for the agent.
    Refused(String),
    PictureRoom(PictureRoom),
}

/// The width and height a picture gets when opened in the middle, in points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PictureRoom {
    pub width: f32,
    pub height: f32,
}

/// The map as the window draws it. Places are in the map's own coordinates: `screen = place * zoom + offset`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapLook {
    /// The asking agent's own box, when it runs in one of this window's terminals.
    pub you: Option<String>,
    /// The map on screen that the actions move; none while no map is drawn.
    pub view: Option<LookView>,
    /// False while the map is still arranging itself.
    pub settled: bool,
    pub boxes: Vec<LookBox>,
    pub dots: Vec<LookDot>,
    pub talks: Vec<LookTalk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookPlace {
    /// The map at the top of Agent Activity.
    Pinned,
    /// The full view in the middle.
    Full,
}

/// One map on screen: its size in points and where the map's coordinates sit in it, from its top left corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookView {
    pub place: LookPlace,
    pub width: f32,
    pub height: f32,
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// An agent, or an agent outside this window, by its middle and its size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookBox {
    /// `agent:<terminal id>` or `outside:<label>`.
    pub id: String,
    pub name: String,
    pub outside: bool,
    pub state: Option<RowState>,
    /// The tab group it sits in, by name.
    #[serde(default)]
    pub group: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub in_view: bool,
}

/// A subagent, by its middle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookDot {
    /// `sub:<terminal id>/<subagent id>`.
    pub id: String,
    /// The id of its agent's box.
    pub agent: String,
    pub label: String,
    pub running: bool,
    pub x: f32,
    pub y: f32,
    /// Whether its label is drawn at this zoom.
    pub label_shown: bool,
    pub in_view: bool,
}

/// The messages between two boxes, by the middle of their dashed line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookTalk {
    /// `talk:<its place in the map's talks>`.
    pub id: String,
    /// The ids of the two boxes it joins.
    pub between: [String; 2],
    pub messages: usize,
    /// What its pill reads at this zoom: its newest message in a few words, or the count.
    pub pill: String,
    pub x: f32,
    pub y: f32,
    pub in_view: bool,
}

/// A tooltip's lines, its title first, and the record it is drawn from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapHover {
    pub tip: Vec<String>,
    pub subagent: Option<MapSubagent>,
    pub talk: Option<MapTalk>,
}
