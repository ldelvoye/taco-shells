use serde_json::{Value, json};

use taco_protocol::{MapAnswer, MapAsk};

pub(crate) const USAGE: &str = "map needs an action: look, zoom (factor), move (dx, dy), focus (target), fit, full (open) or hover (target)";
pub(crate) const NO_ANSWER: &str =
    "Taco Shells did not answer. It may be busy, or not the same version as this plugin.";

pub(crate) fn text_result(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}]})
}

pub(crate) fn error_result(text: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": true,
    })
}

fn answer_result(answer: MapAnswer) -> Value {
    let shown = match answer {
        MapAnswer::Look(look) => serde_json::to_string(&look),
        MapAnswer::Hover(hover) => serde_json::to_string(&hover),
        MapAnswer::PictureRoom(room) => serde_json::to_string(&room),
        MapAnswer::Refused(reason) => return error_result(&reason),
    };
    match shown {
        Ok(text) => text_result(&text),
        Err(problem) => error_result(&problem.to_string()),
    }
}

pub fn map_result(
    arguments: Option<&Value>,
    ask_map: &dyn Fn(MapAsk) -> Option<MapAnswer>,
) -> Value {
    let Some(arguments) = arguments else {
        return error_result(USAGE);
    };
    let parsed = serde_json::from_value::<MapAsk>(arguments.clone());
    let Ok(ask) = parsed else {
        return error_result(USAGE);
    };
    if ask == MapAsk::PictureRoom {
        return error_result(USAGE);
    }

    let answer = ask_map(ask);
    let Some(answer) = answer else {
        return error_result(NO_ANSWER);
    };
    answer_result(answer)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn the_map_tool_does_not_take_the_draw_tools_ask() {
        let asked = Cell::new(0);
        let ask_map = |_: MapAsk| {
            asked.set(asked.get() + 1);
            None
        };
        let arguments = json!({"action": "picture_room"});
        let result = map_result(Some(&arguments), &ask_map);
        assert_eq!(result, error_result(USAGE));
        assert_eq!(asked.get(), 0);
    }
}
