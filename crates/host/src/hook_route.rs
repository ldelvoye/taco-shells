//! The hook route: agents' hook messages, resolved to their terminals and handed to the workspace or the window, one at a time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use taco_protocol::{
    FindAnswer, HookCall, HookEvent, HookMessage, MapAnswer, RuntimeAnswer, RuntimeQuery,
    TerminalId,
};
use taco_services::{
    AnswerPart, FIND_NOT_ANSWERED, FindQuestion, MapQuestion, PluginHeard, Question, QuestionKind,
};

use crate::ports::{MapAsked, ServicesOutput, WindowOutput, WindowSender, send_to_window};
use crate::reach::{live_now, with_reach};
use crate::runtime_client::{RUNTIME_ANSWER_WAIT, RuntimeClient};
use crate::supervised::spawn_supervised;
use crate::workspace_host::{SessionRef, WorkspaceHost};

const ACTIVITY_OFF: &str = "Agent Activity is turned off in Taco Shells, so there is no map.";
const FIND_OFF: &str = "Agent Activity is turned off in Taco Shells, so there is nothing to find.";
const ROUTE_NOT_STARTED: &str =
    "Agents' hooks cannot reach the terminals: the thread that routes them did not start.";
const ROUTE_STOPPED: &str = "Agents' hooks stopped reaching the terminals after an internal error. Quit and reopen Taco Shells.";
const FORWARD_WAIT: Duration = Duration::from_secs(1);

struct Waits {
    answer: Duration,
    place: Duration,
}

/// What the hook route calls for each kind of message.
struct Handlers<'a> {
    resolve: &'a dyn Fn(Vec<u32>) -> mpsc::Receiver<Option<RuntimeAnswer>>,
    deliver: &'a dyn Fn(HookEvent),
    ask: &'a dyn Fn(TerminalId, Question),
    show_map: &'a dyn Fn(Option<TerminalId>, MapQuestion),
    find: &'a dyn Fn(Option<TerminalId>, FindQuestion),
    activity_on: &'a dyn Fn() -> bool,
}

type Work = Box<dyn FnOnce() + Send>;

pub(crate) enum Routed {
    Post(HookMessage),
    Question(Question),
    MapAsk(MapQuestion),
    FindAsk(FindQuestion),
}

fn asker_terminal(
    resolve: &dyn Fn(Vec<u32>) -> mpsc::Receiver<Option<RuntimeAnswer>>,
    pids: Vec<u32>,
    wait: Duration,
) -> Option<TerminalId> {
    let answered = resolve(pids);
    let answer = answered.recv_timeout(wait);
    match answer {
        Ok(Some(RuntimeAnswer::Terminal(placed))) => placed,
        _ => None,
    }
}

// One message at a time, each waiting for its own answer, so the workspace hears a session's start before its first state.
fn route_hooks(messages: Receiver<Routed>, waits: Waits, handlers: &Handlers) {
    for routed in messages {
        match routed {
            Routed::Post(message) => route_post(message, &waits, handlers),
            Routed::Question(question) => route_question(question, &waits, handlers),
            Routed::MapAsk(question) => route_map_ask(question, &waits, handlers),
            Routed::FindAsk(question) => route_find_ask(question, &waits, handlers),
        }
    }
}

fn route_post(message: HookMessage, waits: &Waits, handlers: &Handlers) {
    let pids = message.pids.clone();
    let answered = (handlers.resolve)(pids);
    let answer = answered.recv_timeout(waits.answer);
    if let Ok(Some(RuntimeAnswer::Terminal(Some(terminal)))) = answer {
        let event = HookEvent {
            terminal,
            pids: message.pids,
            call: message.call,
        };
        (handlers.deliver)(event);
    }
}

fn route_question(question: Question, waits: &Waits, handlers: &Handlers) {
    // A shell started while Agent Activity was on still loads the plugin; once it is off, no agent is told about the panel.
    if !(handlers.activity_on)() {
        let _ = question.reply.send(AnswerPart::Placed(false));
        return;
    }
    let pids = question.message.pids.clone();
    let answered = (handlers.resolve)(pids);
    let answer = answered.recv_timeout(waits.place);
    if let Ok(Some(RuntimeAnswer::Terminal(Some(terminal)))) = answer {
        let _ = question.reply.send(AnswerPart::Placed(true));
        (handlers.ask)(terminal, question);
    } else {
        let _ = question.reply.send(AnswerPart::Placed(false));
    }
}

fn route_map_ask(question: MapQuestion, waits: &Waits, handlers: &Handlers) {
    if !(handlers.activity_on)() {
        let refused = MapAnswer::Refused(ACTIVITY_OFF.to_string());
        let _ = question.reply.send(refused);
        return;
    }
    // The token let the ask in; its terminal only says which box is the asker's own.
    let pids = question.pids.clone();
    let you = asker_terminal(handlers.resolve, pids, waits.place);
    (handlers.show_map)(you, question);
}

fn route_find_ask(question: FindQuestion, waits: &Waits, handlers: &Handlers) {
    if !(handlers.activity_on)() {
        let refused = FindAnswer::Refused(FIND_OFF.to_string());
        let _ = question.reply.send(refused);
        return;
    }
    let pids = question.pids.clone();
    let you = asker_terminal(handlers.resolve, pids, waits.place);
    (handlers.find)(you, question);
}

fn find_work(answered: mpsc::Receiver<FindAnswer>, reply: mpsc::Sender<FindAnswer>) -> Work {
    Box::new(move || {
        let waited = answered.recv_timeout(FORWARD_WAIT);
        let answer = match waited {
            Ok(found) => with_reach(found, &live_now),
            Err(_) => FindAnswer::Refused(FIND_NOT_ANSWERED.to_string()),
        };
        let _ = reply.send(answer);
    })
}

fn context_work(answered: mpsc::Receiver<Option<String>>, reply: mpsc::Sender<AnswerPart>) -> Work {
    Box::new(move || {
        let waited = answered.recv_timeout(FORWARD_WAIT);
        let Ok(context) = waited else {
            let _ = reply.send(AnswerPart::Context(None));
            return;
        };
        let _ = reply.send(AnswerPart::Context(context));
    })
}

// None with the notes switch off: the stop is answered here, and the workspace is not asked.
fn stop_work(
    notes_on: bool,
    reply: mpsc::Sender<AnswerPart>,
    request: impl FnOnce() -> mpsc::Receiver<Option<String>>,
    record: impl FnOnce() + Send + 'static,
) -> Option<Work> {
    if !notes_on {
        let _ = reply.send(AnswerPart::Nudge(None, None));
        return None;
    }
    let answered = request();
    let work: Work = Box::new(move || {
        let waited = answered.recv_timeout(FORWARD_WAIT);
        if let Ok(Some(reason)) = waited {
            let on_delivered: Work = Box::new(record);
            let _ = reply.send(AnswerPart::Nudge(Some(reason), Some(on_delivered)));
        } else {
            let _ = reply.send(AnswerPart::Nudge(None, None));
        }
    });
    Some(work)
}

fn spawn_answer(work: Work) {
    let builder = thread::Builder::new().name("hook-answer".into());
    let _ = builder.spawn(work);
}

fn ask_workspace(
    question: Question,
    terminal: TerminalId,
    notes_on: bool,
    workspace: &WorkspaceHost,
) {
    let HookCall::AgentHook {
        harness,
        session_id,
        ..
    } = &question.message.call
    else {
        return;
    };
    let session = SessionRef {
        terminal,
        harness: harness.clone(),
        session_id: session_id.clone(),
    };
    let reply = question.reply.clone();
    let work = match &question.kind {
        QuestionKind::Context { source } => {
            let source = source.clone();
            let answered = workspace.session_context(session, source);
            Some(context_work(answered, reply))
        }
        QuestionKind::Stop => {
            let asker = workspace.clone();
            let asked = session.clone();
            let request = move || asker.stop_nudge(asked);
            let recorder = workspace.clone();
            let record = move || recorder.asked_for_note(session);
            stop_work(notes_on, reply, request, record)
        }
    };
    let Some(work) = work else {
        return;
    };
    // The route never waits on the workspace; a late answer is dropped by the responder.
    spawn_answer(work);
}

fn forward_map_ask(window: &WindowSender, you: Option<TerminalId>, question: MapQuestion) {
    let asked = MapAsked {
        you,
        ask: question.ask,
        reply: question.reply,
        answer_by: question.answer_by,
    };
    let _ = window.unbounded_send(WindowOutput::MapAsk(asked));
}

fn answer_find(workspace: &WorkspaceHost, you: Option<TerminalId>, question: FindQuestion) {
    let answered = workspace.find(you, question.ask);
    let work = find_work(answered, question.reply);
    spawn_answer(work);
}

pub(crate) fn start_hook_route(
    runtime: RuntimeClient,
    workspace: WorkspaceHost,
    activity_on: Arc<AtomicBool>,
    plugin_heard: PluginHeard,
    ask_notes_on: Arc<AtomicBool>,
    window: &WindowSender,
) -> Sender<Routed> {
    let (inbox, messages) = unbounded();
    let resolve = move |pids| {
        let query = RuntimeQuery::TerminalForPids { pids };
        runtime.ask(query)
    };
    let asking = workspace.clone();
    let finding = workspace.clone();
    let delivering_activity_on = Arc::clone(&activity_on);
    let deliver = move |event: HookEvent| {
        let is_on = delivering_activity_on.load(Ordering::SeqCst);
        if is_on {
            // While on, only the plugin's posts get through, so any post means the plugin loaded in this terminal.
            plugin_heard.note(event.terminal.clone());
        }
        workspace.hook(event);
    };
    let ask = move |terminal, question| {
        let notes_on = ask_notes_on.load(Ordering::SeqCst);
        ask_workspace(question, terminal, notes_on, &asking);
    };
    let map_window = window.clone();
    let show_map = move |you, question: MapQuestion| forward_map_ask(&map_window, you, question);
    let find = move |you, question: FindQuestion| answer_find(&finding, you, question);
    let is_on = move || activity_on.load(Ordering::SeqCst);
    let route = move || {
        let waits = Waits {
            answer: RUNTIME_ANSWER_WAIT,
            place: taco_protocol::deadlines::QUESTION_PLACE,
        };
        let handlers = Handlers {
            resolve: &resolve,
            deliver: &deliver,
            ask: &ask,
            show_map: &show_map,
            find: &find,
            activity_on: &is_on,
        };
        route_hooks(messages, waits, &handlers)
    };
    let spawned = spawn_supervised("hook-route", ROUTE_STOPPED, window.clone(), route);
    if spawned.is_err() {
        let problem = ROUTE_NOT_STARTED.to_string();
        send_to_window(window, ServicesOutput::Problem(problem));
    }
    inbox
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use crossbeam_channel::unbounded;
    use taco_protocol::{
        FindAnswer, FindAsk, HarnessId, HookCall, HookEvent, HookMessage, MapAnswer, MapAsk,
        RuntimeAnswer, TerminalId,
    };
    use taco_services::{AnswerPart, FindQuestion, MapQuestion, Question, QuestionKind};

    use super::{FIND_OFF, Handlers, Routed, Waits, route_hooks, stop_work};

    const WAIT: Duration = Duration::from_secs(2);
    const SHORT_ANSWER_WAIT: Duration = Duration::from_millis(50);
    const SHORT_WAITS: Waits = Waits {
        answer: SHORT_ANSWER_WAIT,
        place: SHORT_ANSWER_WAIT,
    };

    fn no_ask(_: TerminalId, _: Question) {}

    fn no_map(_: Option<TerminalId>, _: MapQuestion) {}

    fn no_find(_: Option<TerminalId>, _: FindQuestion) {}

    fn placed_unless_pid_is_12(pids: Vec<u32>) -> mpsc::Receiver<Option<RuntimeAnswer>> {
        let (answer, answered) = mpsc::channel();
        let found = match pids[0] {
            12 => None,
            pid => Some(terminal(&format!("terminal-{pid}"))),
        };
        answer.send(Some(RuntimeAnswer::Terminal(found))).unwrap();
        answered
    }

    fn question(pid: u32) -> (Question, mpsc::Receiver<AnswerPart>) {
        let (reply, replies) = mpsc::channel();
        let asked = Question {
            kind: QuestionKind::Stop,
            message: message(pid, "s"),
            reply,
        };
        (asked, replies)
    }

    fn call(session: &str) -> HookCall {
        HookCall::AgentEnd {
            harness: HarnessId("claude".to_string()),
            session_id: session.to_string(),
        }
    }

    fn message(pid: u32, session: &str) -> HookMessage {
        let pids = vec![pid];
        let call = call(session);
        HookMessage { pids, call }
    }

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    #[test]
    fn hook_events_reach_the_workspace_in_arrival_order_and_unresolved_ones_are_dropped() {
        let (inbox, messages) = unbounded();
        for (pid, session) in [(1, "a"), (2, "lost"), (3, "b"), (4, "unanswered")] {
            let next = message(pid, session);
            inbox.send(Routed::Post(next)).unwrap();
        }
        drop(inbox);

        let (handed_out, first_ask) = mpsc::channel();
        let (kept_alive, _never_answered) = mpsc::channel::<mpsc::Sender<Option<RuntimeAnswer>>>();
        let handed_out = Mutex::new(handed_out);
        let kept_alive = Mutex::new(kept_alive);
        let resolve = move |pids: Vec<u32>| {
            let (answer, answered) = mpsc::channel();
            match pids[0] {
                1 => {
                    let sender = handed_out.lock().unwrap();
                    sender.send(answer).unwrap();
                }
                2 => {
                    let none = Some(RuntimeAnswer::Terminal(None));
                    answer.send(none).unwrap();
                }
                3 => {
                    let found = Some(RuntimeAnswer::Terminal(Some(terminal("terminal-b"))));
                    answer.send(found).unwrap();
                }
                _ => {
                    let holder = kept_alive.lock().unwrap();
                    holder.send(answer).unwrap();
                }
            }
            answered
        };
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let delivered_in_route = Arc::clone(&delivered);
        let deliver = move |event: HookEvent| {
            let mut events = delivered_in_route.lock().unwrap();
            events.push(event);
        };

        let route = thread::spawn(move || {
            let handlers = Handlers {
                resolve: &resolve,
                deliver: &deliver,
                ask: &no_ask,
                show_map: &no_map,
                find: &no_find,
                activity_on: &|| true,
            };
            route_hooks(messages, SHORT_WAITS, &handlers)
        });
        let first_answer = first_ask.recv_timeout(WAIT).unwrap();
        let found = Some(RuntimeAnswer::Terminal(Some(terminal("terminal-a"))));
        first_answer.send(found).unwrap();
        route.join().unwrap();

        let delivered = delivered.lock().unwrap().clone();
        let expected = vec![
            HookEvent {
                terminal: terminal("terminal-a"),
                pids: vec![1],
                call: call("a"),
            },
            HookEvent {
                terminal: terminal("terminal-b"),
                pids: vec![3],
                call: call("b"),
            },
        ];
        assert_eq!(delivered, expected);
    }

    #[test]
    fn a_question_is_asked_in_its_terminal_only_when_placed_and_while_agent_activity_is_on() {
        // Whether Agent Activity is on, which is also whether the placed question is this app's; what the workspace is asked.
        let cases = [
            (true, vec![(terminal("terminal-11"), vec![11])]),
            (false, Vec::new()),
        ];
        for (activity_on, expected_asked) in cases {
            let (inbox, messages) = unbounded();
            let (placed, placed_replies) = question(11);
            let (unplaced, unplaced_replies) = question(12);
            inbox.send(Routed::Question(placed)).unwrap();
            inbox.send(Routed::Question(unplaced)).unwrap();
            drop(inbox);

            let asked = Arc::new(Mutex::new(Vec::new()));
            let asked_in_route = Arc::clone(&asked);
            let ask = move |terminal: TerminalId, question: Question| {
                let mut asked = asked_in_route.lock().unwrap();
                asked.push((terminal, question.message.pids));
            };
            let handlers = Handlers {
                resolve: &placed_unless_pid_is_12,
                deliver: &|_| {},
                ask: &ask,
                show_map: &no_map,
                find: &no_find,
                activity_on: &move || activity_on,
            };
            route_hooks(messages, SHORT_WAITS, &handlers);

            let first = placed_replies.recv_timeout(WAIT).unwrap();
            let AnswerPart::Placed(mine) = first else {
                panic!("the placed question is answered with whether it is this app's");
            };
            assert_eq!(mine, activity_on, "activity on: {activity_on}");
            let second = unplaced_replies.recv_timeout(WAIT).unwrap();
            assert!(matches!(second, AnswerPart::Placed(false)));
            let asked = asked.lock().unwrap().clone();
            assert_eq!(asked, expected_asked, "activity on: {activity_on}");
        }
    }

    #[test]
    fn a_map_ask_reaches_the_window_with_the_askers_terminal_and_is_refused_while_agent_activity_is_off()
     {
        let cases = [
            (true, vec![Some(terminal("terminal-11")), None]),
            (false, Vec::new()),
        ];
        for (activity_on, expected_shown) in cases {
            let (inbox, messages) = unbounded();
            let (first_reply, first_replies) = mpsc::channel();
            let (second_reply, second_replies) = mpsc::channel();
            for (pid, reply) in [(11, first_reply), (12, second_reply)] {
                let ask = MapQuestion {
                    pids: vec![pid],
                    ask: MapAsk::Look,
                    reply,
                    answer_by: Instant::now() + WAIT,
                };
                inbox.send(Routed::MapAsk(ask)).unwrap();
            }
            drop(inbox);

            let shown = Arc::new(Mutex::new(Vec::new()));
            let shown_in_route = Arc::clone(&shown);
            let show_map = move |you: Option<TerminalId>, _: MapQuestion| {
                let mut shown = shown_in_route.lock().unwrap();
                shown.push(you);
            };
            let handlers = Handlers {
                resolve: &placed_unless_pid_is_12,
                deliver: &|_| {},
                ask: &no_ask,
                show_map: &show_map,
                find: &no_find,
                activity_on: &move || activity_on,
            };
            route_hooks(messages, SHORT_WAITS, &handlers);

            let shown = shown.lock().unwrap().clone();
            assert_eq!(shown, expected_shown, "activity on: {activity_on}");
            if !activity_on {
                for replies in [first_replies, second_replies] {
                    let answer = replies.recv_timeout(WAIT).unwrap();
                    assert!(matches!(answer, MapAnswer::Refused(_)), "{answer:?}");
                }
            }
        }
    }

    #[test]
    fn a_find_ask_reaches_the_workspace_with_the_askers_terminal_and_is_refused_while_agent_activity_is_off()
     {
        let cases = [
            (true, vec![Some(terminal("terminal-11")), None]),
            (false, Vec::new()),
        ];
        for (activity_on, expected_found) in cases {
            let (inbox, messages) = unbounded();
            let (first_reply, first_replies) = mpsc::channel();
            let (second_reply, second_replies) = mpsc::channel();
            for (pid, reply) in [(11, first_reply), (12, second_reply)] {
                let ask = FindQuestion {
                    pids: vec![pid],
                    ask: FindAsk::Topics { text: None },
                    reply,
                    answer_by: Instant::now() + WAIT,
                };
                inbox.send(Routed::FindAsk(ask)).unwrap();
            }
            drop(inbox);

            let found = Arc::new(Mutex::new(Vec::new()));
            let found_in_route = Arc::clone(&found);
            let find = move |you: Option<TerminalId>, _: FindQuestion| {
                let mut found = found_in_route.lock().unwrap();
                found.push(you);
            };
            let handlers = Handlers {
                resolve: &placed_unless_pid_is_12,
                deliver: &|_| {},
                ask: &no_ask,
                show_map: &no_map,
                find: &find,
                activity_on: &move || activity_on,
            };
            route_hooks(messages, SHORT_WAITS, &handlers);

            let found = found.lock().unwrap().clone();
            assert_eq!(found, expected_found, "activity on: {activity_on}");
            if !activity_on {
                for replies in [first_replies, second_replies] {
                    let answer = replies.recv_timeout(WAIT).unwrap();
                    let refused = FindAnswer::Refused(FIND_OFF.to_string());
                    assert_eq!(answer, refused);
                }
            }
        }
    }

    #[test]
    fn a_question_is_asked_after_the_posts_queued_before_it_are_delivered() {
        let (inbox, messages) = unbounded();
        let (asked, _replies) = question(2);
        inbox.send(Routed::Post(message(1, "a"))).unwrap();
        inbox.send(Routed::Question(asked)).unwrap();
        inbox.send(Routed::Post(message(3, "b"))).unwrap();
        drop(inbox);

        let log = Arc::new(Mutex::new(Vec::new()));
        let delivered_log = Arc::clone(&log);
        let deliver = move |event: HookEvent| {
            let mut log = delivered_log.lock().unwrap();
            log.push(format!("deliver {}", event.terminal.0));
        };
        let asked_log = Arc::clone(&log);
        let ask = move |terminal: TerminalId, _: Question| {
            let mut log = asked_log.lock().unwrap();
            log.push(format!("ask {}", terminal.0));
        };
        let handlers = Handlers {
            resolve: &placed_unless_pid_is_12,
            deliver: &deliver,
            ask: &ask,
            show_map: &no_map,
            find: &no_find,
            activity_on: &|| true,
        };
        route_hooks(messages, SHORT_WAITS, &handlers);

        let expected = vec!["deliver terminal-1", "ask terminal-2", "deliver terminal-3"];
        assert_eq!(*log.lock().unwrap(), expected);
    }

    #[test]
    fn a_stop_is_nudged_only_with_the_notes_switch_on_and_its_reason_is_recorded_once_delivered() {
        // Off: answered at once with no nudge, and the workspace is not asked.
        let (reply, replies) = mpsc::channel();
        let request = || -> mpsc::Receiver<Option<String>> { panic!("the workspace was asked") };
        let work = stop_work(false, reply, request, || {});
        assert!(work.is_none());
        let part = replies.recv_timeout(WAIT).unwrap();
        assert!(matches!(part, AnswerPart::Nudge(None, None)));

        // On: the workspace's reason is forwarded, and recorded only once delivered.
        let (reply, replies) = mpsc::channel();
        let (answer, answered) = mpsc::channel();
        answer.send(Some(String::from("write a note"))).unwrap();
        let recorded = Arc::new(Mutex::new(false));
        let recorded_by_hand = Arc::clone(&recorded);
        let record = move || *recorded_by_hand.lock().unwrap() = true;

        let work = stop_work(true, reply, move || answered, record).unwrap();
        work();

        let part = replies.recv_timeout(WAIT).unwrap();
        let AnswerPart::Nudge(Some(reason), Some(on_delivered)) = part else {
            panic!("expected a nudge with a record");
        };
        assert_eq!(reason, "write a note");
        assert!(!*recorded.lock().unwrap());
        on_delivered();
        assert!(*recorded.lock().unwrap());
    }
}
