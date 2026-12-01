use serde_json::{Value, json};
use taco_agents::{MAP_TOOL, NOTE_TOOL, NOW_TOOL, SHARE_KINDS, SHARE_TOOL};

fn text_tool(name: &str, description: &str) -> Value {
    let schema = json!({
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
    });
    json!({"name": name, "description": description, "inputSchema": schema})
}

fn share_tool() -> Value {
    let description = "Put something in the user's Shared list: a document, an image, a pull request or an artifact you made yourself, or an artifact you read and judge important. Never sources or reference links.";
    let schema = json!({
        "type": "object",
        "properties": {
            "kind": {
                "type": "string",
                "enum": SHARE_KINDS,
            },
            "title": {"type": "string", "description": "A few words."},
            "target": {"type": "string", "description": "A path or a URL."},
            "body": {
                "type": "string",
                "description": "The text itself, when there is no file or URL.",
            },
        },
        "required": ["kind", "title"],
    });
    json!({"name": SHARE_TOOL, "description": description, "inputSchema": schema})
}

fn map_tool() -> Value {
    let description = "See the agent map the user sees in Taco Shells, and move it. Use it only when the user asks about the map or asks to be shown something on it, or when you are checking how the map draws. look returns what is drawn: agents and outside agents (boxes), subagents (dots) and the messages between agents (talks), each with an id and its place in the map's own coordinates, plus the view, where screen = place * zoom + offset. zoom, move, focus, fit and full change the user's own view and answer with the new look; after full, look again once it is drawn. hover returns what the tooltip of one id says, with the record behind it.";
    let schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["look", "zoom", "move", "focus", "fit", "full", "hover"],
            },
            "factor": {
                "type": "number",
                "description": "For zoom: above 1 zooms in, below 1 zooms out.",
            },
            "dx": {
                "type": "number",
                "description": "For move: points on screen, positive moves the map right.",
            },
            "dy": {
                "type": "number",
                "description": "For move: points on screen, positive moves the map down.",
            },
            "target": {
                "type": "string",
                "description": "For focus and hover: an id from look.",
            },
            "open": {
                "type": "boolean",
                "description": "For full: true opens the full view, false closes it.",
            },
        },
        "required": ["action"],
    });
    json!({"name": MAP_TOOL, "description": description, "inputSchema": schema})
}

pub fn tools() -> Vec<Value> {
    let note = text_tool(
        NOTE_TOOL,
        "Add an entry to the user's activity log for this terminal: one or two plain sentences on what you just did, decided or found, written for the user.",
    );
    let now = text_tool(
        NOW_TOOL,
        "Set the one line the user sees for what you are on right now. Replaces the previous line. Under ten words.",
    );
    let share = share_tool();
    let map = map_tool();
    vec![note, now, share, map]
}
