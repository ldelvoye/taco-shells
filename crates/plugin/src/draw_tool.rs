use serde_json::Value;

use taco_protocol::{DEFAULT_ROOM_WIDTH, DRAW_COLOURS, MapAnswer, MapAsk, PictureRoom};

use crate::map_tool::text_result;

const COLOURS_INTRO: &str = "Write each colour as its name in double braces, for example fill=\"{{text}}\". The window fills in the theme's value and changes it with the theme. Use no other colour.";
const RULES: &str = concat!(
    "The rules:\n",
    "- Write one SVG file with a viewBox and no background rectangle. The window's own ground shows through.\n",
    "- Text is never smaller than 12.5 in viewBox units. Set font-family=\"Helvetica Neue, Helvetica, Arial, sans-serif\" on the svg element.\n",
    "- Make the picture as tall as it needs to be. When it holds two or more things, stack them at a size that reads; never shrink things to fit one screen.\n",
    "- Draw for one argument: decide what the picture has to make the reader believe, and let that pick its shape. A process is a flow with the cost on each arrow. Before against after is the same thing drawn twice with only the difference marked. Amounts are bars on one shared axis.\n",
    "- A colour means one thing across the picture. Decide the meanings first, and use {{needs}} only for the problem.\n",
    "- Where the picture shows a quantity, draw it to scale and put the real number on the mark. Never place a mark at an invented position.\n",
    "- End with a caption line that says how to read the picture and where its figures came from.\n",
    "- Save it as a .svg file, then share it with kind \"image\".",
);

pub fn draw_result(ask_map: &dyn Fn(MapAsk) -> Option<MapAnswer>) -> Value {
    let answer = ask_map(MapAsk::PictureRoom);
    let room = room_part(answer);
    let colours = colours_part();
    let text = format!("{room}\n\n{colours}\n\n{RULES}");
    text_result(&text)
}

fn room_part(answer: Option<MapAnswer>) -> String {
    let Some(room) = known_room(answer) else {
        let width = DEFAULT_ROOM_WIDTH.round() as u32;
        return format!(
            "The room is not known. Make the viewBox {width} wide. The picture may be as tall as it needs; the user scrolls."
        );
    };
    let width = room.width.round() as u32;
    let height = room.height.round() as u32;
    format!(
        "The room: {width} by {height} points. Make the viewBox {width} wide. The picture may be as tall as it needs; the user scrolls."
    )
}

fn known_room(answer: Option<MapAnswer>) -> Option<PictureRoom> {
    let Some(MapAnswer::PictureRoom(room)) = answer else {
        return None;
    };
    // A window that has not been drawn yet answers with a room of no size.
    if room.width < 1. || room.height < 1. {
        return None;
    }
    Some(room)
}

fn colours_part() -> String {
    let mut lines = vec![COLOURS_INTRO.to_string()];
    for listed in DRAW_COLOURS {
        let written = as_written(listed.name);
        let line = format!("- {written}: {}", listed.meaning);
        lines.push(line);
    }
    lines.join("\n")
}

fn as_written(name: &str) -> String {
    format!("{{{{{name}}}}}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer_text(ask_map: &dyn Fn(MapAsk) -> Option<MapAnswer>) -> String {
        let result = draw_result(ask_map);
        let text = result["content"][0]["text"].as_str().unwrap();
        text.to_string()
    }

    #[test]
    fn the_answer_names_every_colour_the_window_fills_in() {
        let text = answer_text(&|_| None);
        for listed in DRAW_COLOURS {
            let written = as_written(listed.name);
            assert!(text.contains(&written), "{written} is missing");
        }
    }

    #[test]
    fn a_window_that_does_not_answer_still_gets_the_agent_a_width() {
        let refused = || Some(MapAnswer::Refused(String::from("Agent Activity is off.")));
        let not_drawn_yet = PictureRoom {
            width: 0.,
            height: 0.,
        };
        let unanswered: [&dyn Fn(MapAsk) -> Option<MapAnswer>; 3] =
            [&|_| None, &|_| refused(), &|_| {
                Some(MapAnswer::PictureRoom(not_drawn_yet))
            }];
        for ask_map in unanswered {
            let text = answer_text(ask_map);
            assert!(text.contains("not known"), "{text}");
            assert!(text.contains("1100"), "{text}");
        }

        let room = PictureRoom {
            width: 960.,
            height: 622.,
        };
        let answered = answer_text(&|_| Some(MapAnswer::PictureRoom(room)));
        assert!(answered.contains("960 by 622"), "{answered}");
        assert!(!answered.contains("not known"), "{answered}");
    }
}
