use taco_agents::activity_tool_prefix;
use taco_protocol::{ActivityEvent, ActivityKind, ActivityRequest, WorkspaceRequest};

use super::*;
use crate::history::SLOT_SPAN;

#[test]
fn a_terminal_shows_its_sessions_in_order_and_only_the_watched_one_is_streamed() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    ask(
        &mut workspace,
        WorkspaceRequest::OpenTerminal { file: None },
    );

    prompted(&mut workspace, "t1", SESSION, None, "first");
    // a /clear or a new agent in the same terminal starts another session
    prompted(&mut workspace, "t1", OTHER_SESSION, None, "second");
    assert_eq!(logged(&mut workspace, "t1"), vec!["first", "second"]);

    let streamed = prompted(&mut workspace, "t1", OTHER_SESSION, None, "third");
    let appended = activity(&streamed);
    assert!(
        matches!(&appended[..], [ActivityEvent::Appended { entry, .. }] if entry.seq == SLOT_SPAN + 1)
    );
    let own_log = disk.read_log(&key(SESSION));
    let other_log = disk.read_log(&key(OTHER_SESSION));
    assert_eq!((own_log.len(), other_log.len()), (1, 2));
    assert!(own_log[0].contains("first"));
    assert!(other_log[0].contains("second") && other_log[1].contains("third"));

    let elsewhere = "323e4567-e89b-12d3-a456-426614174000";
    let unwatched = prompted(&mut workspace, "t2", elsewhere, None, "elsewhere");
    assert!(activity(&unwatched).is_empty());
    assert_eq!(logged(&mut workspace, "t2"), vec!["elsewhere"]);

    let nothing = ActivityRequest::Watch { terminal: None };
    assert!(workspace.activity(nothing).is_empty());
    let quiet = prompted(&mut workspace, "t2", elsewhere, None, "fourth");
    assert!(
        activity(&quiet).is_empty(),
        "nothing is streamed once no terminal is watched"
    );
    let not_open = ActivityRequest::Watch {
        terminal: Some(id("gone")),
    };
    assert!(workspace.activity(not_open).is_empty());
}

#[test]
fn a_session_resumed_in_a_new_terminal_shows_its_earlier_entries_and_shared_things() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    ask(
        &mut workspace,
        WorkspaceRequest::OpenTerminal { file: None },
    );
    workspace.session_context(&id("t1"), &claude(), SESSION, "startup", 0);
    session_starts(&mut workspace, "t1", SESSION);
    prompted(&mut workspace, "t1", SESSION, None, "early");
    noted(&mut workspace, "t1", "found it");
    let link = serde_json::json!({ "kind": "artifact", "title": "Choices", "target": "https://claude.ai/artifact/abc" });
    shared_by_agent(&mut workspace, link);
    exited(&mut workspace, "t1");
    assert!(!disk.read_log(&key(SESSION)).is_empty());
    assert!(disk.read_state(&key(SESSION)).is_some());

    let watch = ActivityRequest::Watch {
        terminal: Some(id("t2")),
    };
    workspace.activity(watch);
    let resumed = session_starts(&mut workspace, "t2", SESSION);
    workspace.session_context(&id("t2"), &claude(), SESSION, "resume", 0);
    let loaded = activity(&resumed)
        .into_iter()
        .find_map(|event| match event {
            ActivityEvent::Loaded { entries, board, .. } => Some((entries, board)),
            _ => None,
        });
    let (entries, board) = loaded.expect("the start loads t2 again");
    let lines: Vec<String> = entries.into_iter().map(stretch_line).collect();
    assert!(lines.contains(&"asked".to_string()), "{lines:?}");
    assert!(lines.contains(&"note alone".to_string()), "{lines:?}");
    let titles: Vec<String> = board.shared.into_iter().map(|thing| thing.title).collect();
    assert_eq!(titles, ["Choices"]);
    let shown = logged(&mut workspace, "t2");
    assert_eq!(
        shown.last().map(String::as_str),
        Some("SessionStarted { source: Resumed }")
    );
}

#[test]
fn older_pages_run_back_through_every_session_of_a_terminal_in_order() {
    let mut workspace = workspace();
    let third_session = "323e4567-e89b-12d3-a456-426614174000";
    let mut expected = Vec::new();
    for (session, count) in [(SESSION, 150), (OTHER_SESSION, 150), (third_session, 100)] {
        for index in 0..count {
            let prompt = format!("{session} {index}");
            prompted(&mut workspace, "t1", session, None, &prompt);
            expected.push(prompt);
        }
    }

    let watch = ActivityRequest::Watch {
        terminal: Some(id("t1")),
    };
    let out = workspace.activity(watch);
    let Some(ActivityEvent::Loaded {
        mut entries,
        mut complete,
        ..
    }) = activity(&out).pop()
    else {
        panic!("watching t1 loads it");
    };
    assert_eq!((entries.len(), complete), (crate::log::PAGE, false));
    while !complete {
        let older = ActivityRequest::Older {
            terminal: id("t1"),
            before: entries[0].seq,
        };
        let out = workspace.activity(older);
        let Some(ActivityEvent::Older {
            entries: mut page,
            complete: page_complete,
            ..
        }) = activity(&out).pop()
        else {
            panic!("an older page is answered");
        };
        page.append(&mut entries);
        entries = page;
        complete = page_complete;
    }
    let shown: Vec<String> = entries
        .into_iter()
        .filter_map(|entry| match entry.kind {
            ActivityKind::Asked { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(shown, expected);
}

#[test]
fn a_pull_request_shared_in_two_sessions_takes_its_state_on_the_copy_the_panel_shows() {
    let mut workspace = workspace();
    let pull = serde_json::json!({ "kind": "pull_request", "title": "Fix", "target": "https://github.com/o/r/pull/12" });
    shared_by_agent(&mut workspace, pull.clone());
    let tool = format!("{}{SHARE_TOOL}", activity_tool_prefix());
    let shared_again = serde_json::json!({ "tool_name": tool, "tool_input": pull, "cwd": "/work" });
    tool_used_in(&mut workspace, "t1", OTHER_SESSION, shared_again);
    let merged = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": { "command": "gh pr merge 12" },
        "tool_response": { "gitOperation": { "pr": { "number": 12, "action": "merged" } } },
    });
    tool_used_in(&mut workspace, "t1", OTHER_SESSION, merged);

    let watch = ActivityRequest::Watch {
        terminal: Some(id("t1")),
    };
    let out = workspace.activity(watch);
    let Some(ActivityEvent::Loaded { board, .. }) = activity(&out).pop() else {
        panic!("watching t1 loads its board");
    };
    let states: Vec<String> = board
        .shared
        .into_iter()
        .map(|thing| format!("{:?}", thing.target))
        .collect();
    assert_eq!(states.len(), 1, "one pull request, listed once");
    assert!(states[0].contains("Merged"), "{states:?}");
}

#[test]
fn a_clear_marks_the_session_before_it_and_resuming_that_session_lifts_the_mark() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    workspace.session_context(&id("t1"), &claude(), SESSION, "startup", 100);
    workspace.session_context(&id("t1"), &claude(), OTHER_SESSION, "clear", 200);
    let cleared = disk.read_state(&key(SESSION)).unwrap();
    assert!(cleared.contains(r#""cleared_ms":200"#), "{cleared}");
    let after_the_clear = disk.read_state(&key(OTHER_SESSION));
    assert!(!after_the_clear.is_some_and(|text| text.contains(r#""cleared_ms":200"#)));

    workspace.session_context(&id("t1"), &claude(), SESSION, "resume", 300);
    session_starts(&mut workspace, "t1", SESSION);
    let resumed = disk.read_state(&key(SESSION)).unwrap();
    assert!(resumed.contains(r#""cleared_ms":null"#), "{resumed}");
    let lines = stretches(&mut workspace, "t1");
    assert_eq!(
        lines,
        [
            "SessionStarted { source: Cleared }",
            "SessionStarted { source: New }",
            "SessionStarted { source: Resumed }"
        ]
    );
}

#[test]
fn a_relaunch_shows_each_terminal_the_same_sessions() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    prompted(&mut workspace, "t1", SESSION, None, "first");
    prompted(&mut workspace, "t1", OTHER_SESSION, None, "second");
    workspace.flush(1_000);

    let (mut reopened, _) = launched(&disk);
    assert_eq!(logged(&mut reopened, "t1"), vec!["first", "second"]);
}
