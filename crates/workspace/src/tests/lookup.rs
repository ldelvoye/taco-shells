use taco_protocol::{
    ActivityEntry, ActivityKind, Author, FindAnswer, FindAsk, FoundPlace, FoundSession,
    FoundSessions, FoundTopics, LineFrom, SessionState, WorkspaceRequest,
};

use super::*;
use crate::lookup::SHORT_SEARCH;

const THIRD_SESSION: &str = "323e4567-e89b-12d3-a456-426614174000";
const FOURTH_SESSION: &str = "423e4567-e89b-12d3-a456-426614174000";

fn search(workspace: &mut Workspace, you: Option<&str>, text: &str) -> FoundSessions {
    let asker = you.map(id);
    let ask = FindAsk::Search { text: text.into() };
    match workspace.find(asker.as_ref(), ask) {
        FindAnswer::Search(found) => found,
        other => panic!("a search is answered with sessions: {other:?}"),
    }
}

fn topics(workspace: &mut Workspace, text: Option<&str>) -> FoundTopics {
    let ask = FindAsk::Topics {
        text: text.map(str::to_string),
    };
    match workspace.find(None, ask) {
        FindAnswer::Topics(found) => found,
        other => panic!("topics are answered with topics: {other:?}"),
    }
}

fn open_terminals(workspace: &mut Workspace, count: usize) {
    for _ in 0..count {
        ask(workspace, WorkspaceRequest::OpenTerminal { file: None });
    }
}

fn place(row: &str) -> Option<FoundPlace> {
    Some(FoundPlace {
        row: row.into(),
        tab_group: None,
    })
}

fn states(found: &FoundSessions) -> Vec<(String, SessionState, Option<FoundPlace>)> {
    let sessions = found.sessions.iter().map(|session| {
        let id = session.session_id.clone();
        (id, session.state, session.place.clone())
    });
    sessions.collect()
}

fn lines_of(session: &FoundSession) -> Vec<(LineFrom, String)> {
    let lines = session
        .lines
        .iter()
        .map(|line| (line.from, line.text.clone()));
    lines.collect()
}

#[test]
fn a_search_finds_the_sessions_that_wrote_the_text_and_not_the_ones_that_were_only_messaged() {
    let mut workspace = workspace();
    open_terminals(&mut workspace, 3);
    let terminals = [
        ("t1", SESSION, "logo"),
        ("t2", OTHER_SESSION, "rollout"),
        ("t3", THIRD_SESSION, "review"),
        ("t4", FOURTH_SESSION, "asker"),
    ];
    for (terminal, session, row) in terminals {
        session_starts(&mut workspace, terminal, session);
        titled(&mut workspace, terminal, row);
    }
    prompted(&mut workspace, "t1", SESSION, None, "pick up CTRL-113");
    noted_in(
        &mut workspace,
        "t2",
        OTHER_SESSION,
        "CTRL-113 rollout is at 50%",
    );
    let asked = r#"<cross-session-message from="uds:/tmp/cc-socks/9873.sock" from-name="code-83">
Is CTRL-113 done?
</cross-session-message>"#;
    prompted(&mut workspace, "t3", THIRD_SESSION, Some("turn-c"), asked);
    let answered = serde_json::json!({
        "tool_name": "SendMessage",
        "tool_input": { "to": "code-83", "summary": "CTRL-113", "message": "CTRL-113 is done" },
        "tool_response": { "success": true },
        "prompt_id": "turn-c",
    });
    tool_used_in(&mut workspace, "t3", THIRD_SESSION, answered);
    prompted(
        &mut workspace,
        "t4",
        FOURTH_SESSION,
        None,
        "which sessions are on CTRL-113?",
    );

    let found = search(&mut workspace, Some("t4"), "ctrl-113");
    let mut found_states = states(&found);
    found_states.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found_states,
        [
            (SESSION.to_string(), SessionState::Running, place("logo")),
            (
                OTHER_SESSION.to_string(),
                SessionState::Running,
                place("rollout")
            ),
        ]
    );
}

#[test]
fn a_cleared_session_is_found_as_done_and_a_closed_terminals_session_as_stopped() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    open_terminals(&mut workspace, 1);
    session_starts(&mut workspace, "t1", SESSION);
    noted_in(&mut workspace, "t1", SESSION, "CTRL-200 done");
    workspace.session_context(&id("t1"), &claude(), OTHER_SESSION, "clear", 0);
    session_starts(&mut workspace, "t1", OTHER_SESSION);
    noted_in(
        &mut workspace,
        "t1",
        OTHER_SESSION,
        "picked up after the clear",
    );
    session_starts(&mut workspace, "t2", THIRD_SESSION);
    noted_in(&mut workspace, "t2", THIRD_SESSION, "CTRL-200 follow-up");
    exited(&mut workspace, "t2");

    let found = search(&mut workspace, None, "CTRL-200");
    let mut found_states = states(&found);
    found_states.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found_states,
        [
            (SESSION.to_string(), SessionState::Cleared, None),
            (THIRD_SESSION.to_string(), SessionState::Stopped, None),
        ]
    );
    let mut sessions = found.sessions.iter();
    let stopped = sessions.find(|session| session.session_id == THIRD_SESSION);
    let cwd = stopped.and_then(|session| session.cwd.as_deref());
    assert_eq!(cwd, Some("/work/tacos"));

    workspace.flush(1_000);
    let (mut relaunched, _) = launched(&disk);
    let after_relaunch = search(&mut relaunched, None, "CTRL-200");
    assert_eq!(after_relaunch, found);
    let restored = search(&mut relaunched, None, "after the clear");
    assert_eq!(
        states(&restored),
        [(OTHER_SESSION.to_string(), SessionState::Stopped, place(""))],
        "restored but not started yet"
    );
}

#[test]
fn the_row_name_and_the_task_line_count_for_the_session_now_in_the_terminal() {
    let mut workspace = workspace();
    session_starts(&mut workspace, "t1", SESSION);
    titled(&mut workspace, "t1", "CTRL-300 rollout");
    now_set_in(&mut workspace, "t1", SESSION, "Watching CTRL-301");

    let by_row = search(&mut workspace, None, "CTRL-300");
    assert_eq!(by_row.sessions.len(), 1);
    let named = &by_row.sessions[0];
    assert_eq!(named.session_id, SESSION);
    assert_eq!(
        lines_of(named),
        [(LineFrom::RowName, "CTRL-300 rollout".to_string())]
    );

    let by_task = search(&mut workspace, None, "CTRL-301");
    assert_eq!(by_task.sessions.len(), 1);
    let tasked = &by_task.sessions[0];
    assert_eq!(
        lines_of(tasked),
        [(LineFrom::Now, "Watching CTRL-301".to_string())]
    );
    assert_eq!(tasked.now.as_deref(), Some("Watching CTRL-301"));

    workspace.session_context(&id("t1"), &claude(), OTHER_SESSION, "clear", 0);
    session_starts(&mut workspace, "t1", OTHER_SESSION);
    let after_clear = search(&mut workspace, None, "CTRL-300");
    assert_eq!(
        states(&after_clear),
        [(
            OTHER_SESSION.to_string(),
            SessionState::Running,
            place("CTRL-300 rollout")
        )]
    );
    let old_task = search(&mut workspace, None, "CTRL-301");
    assert!(
        old_task.sessions.is_empty(),
        "the task line of a session that no longer runs is not searched"
    );
}

#[test]
fn topics_lists_each_ticket_and_pull_request_with_its_sessions() {
    let mut workspace = workspace();
    open_terminals(&mut workspace, 1);
    noted_in(&mut workspace, "t1", SESSION, "CTRL-113 and CTRL-114");
    // a second mention lists the session once
    noted_in(&mut workspace, "t1", SESSION, "CTRL-113 again");
    let pull = serde_json::json!({ "kind": "pull_request", "title": "Fix CTRL-113", "target": "https://github.com/o/r/pull/7" });
    let tool = format!("{}{SHARE_TOOL}", activity_tool_prefix());
    let shared = serde_json::json!({ "tool_name": tool, "tool_input": pull, "cwd": "/work" });
    tool_used_in(&mut workspace, "t2", OTHER_SESSION, shared);

    let listed = |found: &FoundTopics| {
        let topics = found.topics.iter().map(|topic| {
            let sessions = topic
                .sessions
                .iter()
                .map(|session| session.session_id.clone());
            let ids: Vec<String> = sessions.collect();
            (topic.topic.clone(), ids)
        });
        topics.collect::<Vec<_>>()
    };
    let every = topics(&mut workspace, None);
    assert_eq!(
        listed(&every),
        [
            (
                "CTRL-113".to_string(),
                vec![SESSION.to_string(), OTHER_SESSION.to_string()]
            ),
            ("CTRL-114".to_string(), vec![SESSION.to_string()]),
            ("o/r#7".to_string(), vec![OTHER_SESSION.to_string()]),
        ]
    );
    let narrowed = topics(&mut workspace, Some("ctrl-114"));
    assert_eq!(
        listed(&narrowed),
        [("CTRL-114".to_string(), vec![SESSION.to_string()])]
    );
}

#[test]
fn a_lookup_reads_stored_sessions_without_keeping_them_and_survives_a_broken_file() {
    let disk = Disk::default();
    let mut same_disk = disk.clone();
    let stored = key(THIRD_SESSION);
    let note = ActivityEntry {
        seq: 0,
        at_ms: 5,
        author: Author::Agent,
        kind: ActivityKind::Note {
            text: "CTRL-500 shipped".into(),
            stretch: None,
        },
    };
    let line = serde_json::to_string(&note).unwrap();
    same_disk.append_log(&stored, &line);
    same_disk.append_log(&stored, "not json");
    same_disk.write_state(&stored, "not json");
    let (mut workspace, _) = launched(&disk);
    prompted(&mut workspace, "t1", SESSION, None, "own prompt");

    let found = search(&mut workspace, None, "CTRL-500");
    assert_eq!(
        states(&found),
        [(THIRD_SESSION.to_string(), SessionState::Stopped, None)]
    );
    assert_eq!(
        lines_of(&found.sessions[0]),
        [(LineFrom::Note, "CTRL-500 shipped".to_string())]
    );
    let again = search(&mut workspace, None, "CTRL-500");
    assert_eq!(again, found);
    assert_eq!(logged(&mut workspace, "t1"), ["own prompt"]);

    let short = FindAsk::Search { text: " x ".into() };
    assert_eq!(
        workspace.find(None, short),
        FindAnswer::Refused(SHORT_SEARCH.into())
    );
}
