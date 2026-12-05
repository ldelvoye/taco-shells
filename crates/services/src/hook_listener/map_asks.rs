use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use taco_protocol::{MapAnswer, MapAsk, MapAskBody};

use super::http::write_response;
use super::{ListenerEvent, Serving};

const NOT_ANSWERED: &str = "Taco Shells' window did not answer in time.";

/// An agent's ask about the map, answered by the window.
#[derive(Clone, Debug)]
pub struct MapQuestion {
    pub pids: Vec<u32>,
    pub ask: MapAsk,
    pub reply: Sender<MapAnswer>,
    /// When the listener stops waiting and tells the agent nothing was done.
    pub answer_by: Instant,
}

impl PartialEq for MapQuestion {
    fn eq(&self, other: &MapQuestion) -> bool {
        self.pids == other.pids && self.ask == other.ask
    }
}

pub(super) fn ask_map(
    mut stream: TcpStream,
    sent_token: Option<&str>,
    body: &[u8],
    answer_by: Instant,
    serving: &Serving,
) {
    let token = serving.token.as_str();
    if sent_token != Some(token) {
        write_response(&mut stream, 403, None);
        return;
    }
    let Ok(parsed) = serde_json::from_slice::<MapAskBody>(body) else {
        write_response(&mut stream, 400, None);
        return;
    };

    let (reply, replies) = mpsc::channel();
    let question = MapQuestion {
        pids: parsed.pids,
        ask: parsed.ask,
        reply,
        answer_by,
    };
    let on_event = &serving.on_event;
    on_event(ListenerEvent::MapAsk(question));

    // Answered off the serial loop, so an ask waiting on the window holds up no other post.
    let spare = stream.try_clone();
    let builder = thread::Builder::new().name("map-answer".into());
    let spawned = builder.spawn(move || answer_map_ask(stream, &replies, answer_by));
    if spawned.is_err()
        && let Ok(mut spare) = spare
    {
        let json = answer_json(&not_answered());
        write_response(&mut spare, 200, Some(&json));
    }
}

fn not_answered() -> MapAnswer {
    MapAnswer::Refused(String::from(NOT_ANSWERED))
}

fn answer_json(answer: &MapAnswer) -> String {
    let written = serde_json::to_string(answer);
    match written {
        Ok(text) => text,
        Err(_) => String::from("{}"),
    }
}

fn answer_map_ask(mut stream: TcpStream, replies: &Receiver<MapAnswer>, answer_by: Instant) {
    let left = answer_by.saturating_duration_since(Instant::now());
    let received = replies.recv_timeout(left);
    let answer = match received {
        Ok(answer) => answer,
        Err(_) => not_answered(),
    };
    let json = answer_json(&answer);
    write_response(&mut stream, 200, Some(&json));
}
