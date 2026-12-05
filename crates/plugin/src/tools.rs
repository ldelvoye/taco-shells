use serde_json::{Value, json};
use taco_agents::{DRAW_TOOL, FIND_TOOL, MAP_TOOL, NOTE_TOOL, NOW_TOOL, SHARE_KINDS, SHARE_TOOL};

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

fn find_tool() -> Value {
    let description = "Find which agent sessions in Taco Shells are working on something, from what they have already written, without messaging them. Use it before asking other agents what they are on. search returns the sessions whose own prompts, notes, current-task line, shared things or terminal name contain the text (any case, at least two characters), with the matching lines. Messages between agents and tool steps are not searched, and your own session is left out, so no match means nobody wrote it down, not that nobody is on it. topics lists the ticket ids and pull requests the sessions mention, each with its sessions; give text to narrow it, such as \"CTRL-\". An answer holds at most 20 sessions with 3 lines each, and counts what it left out. Each session has a state: running (reach is who to message: pass its address or its name to SendMessage; with no reach, nobody can be messaged), stopped (it can be resumed: its session id and folder are given) or cleared (it is done: its lines are the record and nobody is there to ask).";
    let schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["search", "topics"],
            },
            "text": {
                "type": "string",
                "description": "For search: the text to look for. For topics: only topics containing it.",
            },
        },
        "required": ["action"],
    });
    json!({"name": FIND_TOOL, "description": description, "inputSchema": schema})
}

fn draw_tool() -> Value {
    let description = "Call this before you draw a diagram or a graphic for the user. It answers with the room a picture has in the window, the colours to name so it follows the theme, and the rules for drawing it.";
    let schema = json!({"type": "object", "properties": {}});
    json!({"name": DRAW_TOOL, "description": description, "inputSchema": schema})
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
    let find = find_tool();
    let draw = draw_tool();
    vec![note, now, share, map, find, draw]
}
