use serde_json::Value;

use super::entries::SESSION_ADDRESS_PREFIX;
use super::text_field;
use crate::harness::LiveSession;

pub(super) fn read_live_session(text: &str) -> Option<LiveSession> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    let object = parsed.as_object()?;
    let session_id = text_field(object, "sessionId")?;
    let name = text_field(object, "name");
    let socket = text_field(object, "messagingSocketPath");
    let address = socket.map(|path| format!("{SESSION_ADDRESS_PREFIX}{path}"));
    let started = object.get("startedAt");
    let started_ms = started.and_then(Value::as_u64);
    Some(LiveSession {
        session_id: session_id.to_string(),
        name: name.map(str::to_string),
        address,
        started_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION_ID: &str = "311ceba8-44f8-468f-bc52-ce8f6ad735a4";

    #[test]
    fn a_live_session_file_gives_the_session_its_name_and_its_address() {
        let whole = format!(
            r#"{{"pid":14470,"sessionId":"{SESSION_ID}","cwd":"/work","startedAt":1796110476689,"kind":"interactive","messagingSocketPath":"/tmp/cc-socks/14470.sock","name":"code-0b","status":"busy"}}"#
        );
        let read = read_live_session(&whole);
        let expected = LiveSession {
            session_id: SESSION_ID.to_string(),
            name: Some("code-0b".to_string()),
            address: Some("uds:/tmp/cc-socks/14470.sock".to_string()),
            started_ms: Some(1796110476689),
        };
        assert_eq!(read, Some(expected));

        let bare = format!(
            r#"{{"pid":14470,"sessionId":"{SESSION_ID}","cwd":"/work","startedAt":1796110476689,"kind":"interactive","status":"busy"}}"#
        );
        let read = read_live_session(&bare).unwrap();
        assert_eq!(read.name, None);
        assert_eq!(read.address, None);

        assert_eq!(read_live_session("{}"), None);
        assert_eq!(read_live_session("not json"), None);
    }
}
