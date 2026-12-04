use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use taco_protocol::{FindAnswer, FindAsk, FindAskBody};

use super::http::write_response;
use super::{ListenerEvent, Serving};

/// What an agent is told when its ask to find sessions got no answer in time.
pub const FIND_NOT_ANSWERED: &str = "Taco Shells did not answer in time.";

/// An agent's ask to find sessions, answered by the workspace.
#[derive(Clone, Debug)]
pub struct FindQuestion {
    pub pids: Vec<u32>,
    pub ask: FindAsk,
    pub reply: Sender<FindAnswer>,
    pub answer_by: Instant,
}

impl PartialEq for FindQuestion {
    fn eq(&self, other: &FindQuestion) -> bool {
        self.pids == other.pids && self.ask == other.ask
    }
}

pub(super) fn ask_find(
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
    let Ok(parsed) = serde_json::from_slice::<FindAskBody>(body) else {
        write_response(&mut stream, 400, None);
        return;
    };

    let (reply, replies) = mpsc::channel();
    let question = FindQuestion {
        pids: parsed.pids,
        ask: parsed.ask,
        reply,
        answer_by,
    };
    let on_event = &serving.on_event;
    on_event(ListenerEvent::FindAsk(question));

    let spare = stream.try_clone();
    let builder = thread::Builder::new().name("find-answer".into());
    let spawned = builder.spawn(move || answer_find_ask(stream, &replies, answer_by));
    if spawned.is_err()
        && let Ok(mut spare) = spare
    {
        let json = answer_json(&not_answered());
        write_response(&mut spare, 200, Some(&json));
    }
}

fn not_answered() -> FindAnswer {
    FindAnswer::Refused(String::from(FIND_NOT_ANSWERED))
}

fn answer_json(answer: &FindAnswer) -> String {
    let written = serde_json::to_string(answer);
    match written {
        Ok(text) => text,
        Err(_) => String::from("{}"),
    }
}

fn answer_find_ask(mut stream: TcpStream, replies: &Receiver<FindAnswer>, answer_by: Instant) {
    let left = answer_by.saturating_duration_since(Instant::now());
    let received = replies.recv_timeout(left);
    let answer = match received {
        Ok(answer) => answer,
        Err(_) => not_answered(),
    };
    let json = answer_json(&answer);
    write_response(&mut stream, 200, Some(&json));
}
