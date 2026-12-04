use serde_json::Value;

use taco_protocol::{FindAnswer, FindAsk};

use crate::map_tool::{NO_ANSWER, error_result, text_result};

pub(crate) const USAGE: &str = "find needs an action: search (text) or topics (optional text)";

fn answer_result(answer: FindAnswer) -> Value {
    let shown = match answer {
        FindAnswer::Search(found) => serde_json::to_string(&found),
        FindAnswer::Topics(found) => serde_json::to_string(&found),
        FindAnswer::Refused(reason) => return error_result(&reason),
    };
    match shown {
        Ok(text) => text_result(&text),
        Err(problem) => error_result(&problem.to_string()),
    }
}

pub fn find_result(
    arguments: Option<&Value>,
    ask_find: &dyn Fn(FindAsk) -> Option<FindAnswer>,
) -> Value {
    let Some(arguments) = arguments else {
        return error_result(USAGE);
    };
    let parsed = serde_json::from_value::<FindAsk>(arguments.clone());
    let Ok(ask) = parsed else {
        return error_result(USAGE);
    };

    let answer = ask_find(ask);
    let Some(answer) = answer else {
        return error_result(NO_ANSWER);
    };
    answer_result(answer)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;
    use taco_protocol::{FoundSession, FoundSessions, HarnessId, SessionState};

    use super::*;

    const SESSION_ID: &str = "311ceba8-44f8-468f-bc52-ce8f6ad735a4";

    fn found() -> FoundSessions {
        let session = FoundSession {
            harness: HarnessId("claude".into()),
            session_id: SESSION_ID.into(),
            state: SessionState::Stopped,
            now: None,
            cwd: None,
            place: None,
            reach: None,
            lines: Vec::new(),
            more_lines: 0,
        };
        FoundSessions {
            sessions: vec![session],
            more: 0,
        }
    }

    fn shown_text(result: &Value) -> &str {
        result["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn a_find_call_asks_the_app_and_a_malformed_one_asks_nothing() {
        let asked = RefCell::new(Vec::new());
        let ask_find = |ask: FindAsk| {
            asked.borrow_mut().push(ask);
            Some(FindAnswer::Search(found()))
        };
        let search = json!({"action": "search", "text": "CTRL-113"});
        let result = find_result(Some(&search), &ask_find);
        assert_eq!(result["isError"], Value::Null);
        assert!(shown_text(&result).contains(SESSION_ID));
        let topics = json!({"action": "topics"});
        find_result(Some(&topics), &ask_find);
        let expected = vec![
            FindAsk::Search {
                text: "CTRL-113".into(),
            },
            FindAsk::Topics { text: None },
        ];
        assert_eq!(*asked.borrow(), expected);

        let look = json!({"action": "look"});
        let search_without_text = json!({"action": "search"});
        for arguments in [None, Some(&look), Some(&search_without_text)] {
            let result = find_result(arguments, &ask_find);
            assert_eq!(result["isError"], true);
            assert_eq!(shown_text(&result), USAGE);
        }
        assert_eq!(asked.borrow().len(), 2);

        let unanswered = find_result(Some(&topics), &|_| None);
        assert_eq!(unanswered["isError"], true);
        assert_eq!(shown_text(&unanswered), NO_ANSWER);
        let refuse = |_: FindAsk| Some(FindAnswer::Refused("off".into()));
        let refused = find_result(Some(&topics), &refuse);
        assert_eq!(refused["isError"], true);
        assert_eq!(shown_text(&refused), "off");
    }
}
