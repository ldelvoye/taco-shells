use taco_agents::{NOTE_TOOL, activity_tool_prefix};
use taco_protocol::{
    ActivityEvent, ActivityKind, ActivityRequest, AgentMap, Author, HarnessId, HookCall, MapPeer,
    SharedTarget, WorkspaceRequest,
};

use super::*;
use crate::activity::KEPT_LOG_MS;
use crate::history::SLOT_SPAN;
use crate::workspace::SWEEP_EVERY_MS;

const OTHER_SESSION: &str = "223e4567-e89b-12d3-a456-426614174000";

fn tool_used(workspace: &mut Workspace, terminal: &str, payload: serde_json::Value) {
    tool_used_in(workspace, terminal, SESSION, payload);
}

fn tool_used_in(
    workspace: &mut Workspace,
    terminal: &str,
    session_id: &str,
    payload: serde_json::Value,
) -> Vec<Outbound> {
    let call = HookCall::AgentHook {
        harness: claude(),
        session_id: session_id.into(),
        event: "PostToolUse".into(),
        payload: payload.to_string(),
    };
    hook(workspace, terminal, call, 0)
}

fn ran(workspace: &mut Workspace, terminal: &str, command: &str) {
    let payload = serde_json::json!({ "tool_name": "Bash", "tool_input": { "command": command } });
    tool_used(workspace, terminal, payload);
}

fn noted(workspace: &mut Workspace, terminal: &str, text: &str) {
    noted_in(workspace, terminal, SESSION, text);
}

fn noted_in(workspace: &mut Workspace, terminal: &str, session_id: &str, text: &str) {
    let tool = format!("{}{NOTE_TOOL}", activity_tool_prefix());
    let payload = serde_json::json!({ "tool_name": tool, "tool_input": { "text": text } });
    tool_used_in(workspace, terminal, session_id, payload);
}

/// Each entry of a terminal's log as a short line: "step 3 in 2", "note in 2", "note alone", "asked".
fn stretches(workspace: &mut Workspace, terminal: &str) -> Vec<String> {
    let entries = loaded_entries(workspace, terminal);
    let lines = entries.into_iter().map(stretch_line);
    lines.collect()
}

#[test]
fn a_terminal_shows_its_sessions_in_order_and_only_the_watched_one_is_streamed() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    ask(
        &mut workspace,
        WorkspaceRequest::OpenTerminal { file: None },
    );

    prompted(&mut workspace, "t1", SESSION, None, "first");
    // a /clear, a compaction or a new agent in the same terminal starts another session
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
fn a_subagent_report_is_logged_under_what_the_subagent_was_started_for() {
    let mut workspace = workspace();
    let launched = serde_json::json!({
        "tool_name": "Agent",
        "tool_input": { "description": "Probe subagent hand-back" },
        "tool_response": { "agentId": "ad076c4e" },
    });
    tool_used(&mut workspace, "t1", launched);
    let report = |agent: &str| {
        format!(
            "<agent-message from=\"{agent}\">\n[Subagent hand-back] The report follows:\n  done\n</agent-message>"
        )
    };
    prompted(&mut workspace, "t1", SESSION, None, &report("ad076c4e"));
    prompted(
        &mut workspace,
        "t1",
        SESSION,
        None,
        &report("never-started"),
    );

    let lines = stretches(&mut workspace, "t1");
    assert_eq!(
        lines[1..],
        [
            "message from Probe subagent hand-back",
            "message from subagent"
        ]
    );
}

#[test]
fn a_log_file_stays_small_and_a_failed_write_is_made_good_by_the_next_one() {
    let disk = Disk::default();
    let mut workspace = Workspace::new(options_on(&disk, 0));
    workspace.start(0);
    let lines = |disk: &Disk| disk.read_log(&key(SESSION)).len();

    for index in 0..crate::log::REWRITE_AT_LINES {
        prompted(&mut workspace, "t1", SESSION, None, &index.to_string());
    }
    assert_eq!(
        lines(&disk),
        crate::log::KEPT_ENTRIES,
        "rewritten down to what it keeps"
    );

    disk.fail(true);
    prompted(&mut workspace, "t1", SESSION, None, "lost on the disk");
    disk.fail(false);
    prompted(&mut workspace, "t1", SESSION, None, "after");
    let on_disk = disk.read_log(&key(SESSION));
    assert_eq!(on_disk.len(), crate::log::KEPT_ENTRIES);
    assert!(on_disk[on_disk.len() - 2].contains("lost on the disk"));
}

#[test]
fn hook_payloads_become_messages_steps_and_notes_in_their_turns_stretch() {
    let mut workspace = workspace();
    let step_of = |workspace: &mut Workspace, command: &str, turn: &str, subagent: bool| {
        let mut payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "prompt_id": turn,
        });
        if subagent {
            payload["agent_id"] = serde_json::json!("helper-1");
        }
        tool_used(workspace, "t1", payload);
    };
    let messages = r#"<cross-session-message from="uds:/tmp/cc-socks/9873.sock" from-name="code-83">
Look into the logo.
</cross-session-message><cross-session-message from="uds:/tmp/cc-socks/9879.sock" from-name="code-f1">
The route is up.
</cross-session-message>"#;
    prompted(&mut workspace, "t1", SESSION, Some("turn-a"), messages);
    step_of(&mut workspace, "cargo test", "turn-a", false);
    let sent = serde_json::json!({
        "tool_name": "SendMessage",
        "tool_input": { "to": "code-83", "summary": "s", "message": "On it" },
        "tool_response": { "success": true },
        "prompt_id": "turn-a",
    });
    tool_used(&mut workspace, "t1", sent);
    noted(&mut workspace, "t1", "Found it");
    // a background helper finishing after the note
    step_of(&mut workspace, "grep logo", "turn-a", true);

    let expected = [
        "message from code-83",
        "message from code-f1",
        "step 2 in 2",
        "sent 3 in 2",
        "note in 2",
        "step 5 in 2",
    ];
    assert_eq!(stretches(&mut workspace, "t1"), expected);
}

#[test]
fn the_now_line_shows_for_its_own_session_and_through_a_compaction() {
    let disk = Disk::default();
    let mut unreadable = disk.clone();
    unreadable.write_state(&key(SESSION), "not json");
    let mut workspace = Workspace::new(options_on(&disk, 0));
    workspace.start(0);
    ask(
        &mut workspace,
        WorkspaceRequest::OpenTerminal { file: None },
    );
    session_starts(&mut workspace, "t1", SESSION);
    assert_eq!(
        watched_now(&mut workspace, "t1"),
        None,
        "an unreadable state file is an empty board"
    );

    let set = now_set(&mut workspace, "t1", "Reading the PTY code");
    assert_eq!(
        now_lines(&set),
        vec![Some("Reading the PTY code".to_string())]
    );
    let replaced = now_set(&mut workspace, "t1", "Writing the plan");
    assert_eq!(
        now_lines(&replaced),
        vec![Some("Writing the plan".to_string())]
    );
    let again = now_set(&mut workspace, "t1", "Writing the plan");
    assert!(
        now_lines(&again).is_empty(),
        "the same line again sends nothing"
    );
    let elsewhere = "323e4567-e89b-12d3-a456-426614174000";
    session_starts(&mut workspace, "t2", elsewhere);
    let unwatched = now_set_in(&mut workspace, "t2", elsewhere, "Elsewhere");
    assert!(
        activity(&unwatched).is_empty(),
        "only the watched terminal's board goes out"
    );
    let compacted = session_starts(&mut workspace, "t1", SESSION);
    assert!(now_lines(&compacted).is_empty(), "a compaction keeps it");

    let cleared = session_starts(&mut workspace, "t1", OTHER_SESSION);
    assert_eq!(now_lines(&cleared), vec![None], "a new session hides it");
}

#[test]
fn a_shared_thing_tops_shared_logs_a_line_of_its_own_and_opens_to_its_text() {
    let mut workspace = workspace();
    let watch = ActivityRequest::Watch {
        terminal: Some(id("t1")),
    };
    workspace.activity(watch);

    ran(&mut workspace, "t1", "cargo test");
    let plan = serde_json::json!({ "kind": "document", "title": "Plan", "target": "plan.md" });
    let first = shared_by_agent(&mut workspace, plan.clone());
    assert_eq!(shared_lists(&first), vec![vec!["Plan (Document)"]]);
    let finding =
        serde_json::json!({ "kind": "other", "title": "Finding", "body": "The font stops short." });
    shared_by_agent(&mut workspace, finding);
    let again = shared_by_agent(&mut workspace, plan);
    assert_eq!(
        shared_lists(&again),
        vec![vec!["Plan (Document)", "Finding (Note)"]],
        "sharing the same file again moves it up rather than listing it twice"
    );
    noted(&mut workspace, "t1", "Wrote the plan");
    assert_eq!(
        stretches(&mut workspace, "t1"),
        [
            "step 0 in 0",
            "Shared { thing: 0, title: \"Plan\" }",
            "Shared { thing: 1, title: \"Finding\" }",
            "Shared { thing: 2, title: \"Plan\" }",
            "note in 0"
        ],
        "a share is a line of its own and leaves the stretch for the note"
    );

    let opened = workspace.activity(ActivityRequest::Body {
        terminal: id("t1"),
        thing: 1,
    });
    let Some(ActivityEvent::Body { body, .. }) = activity(&opened).pop() else {
        panic!("a body request is answered");
    };
    assert_eq!(body.as_deref(), Some("The font stops short."));
}

#[test]
fn the_app_adds_what_the_agent_opened_or_wrote_and_shows_a_pull_requests_state_once_seen() {
    let mut workspace = workspace();
    let watch = ActivityRequest::Watch {
        terminal: Some(id("t1")),
    };
    let gh = |workspace: &mut Workspace, operation: serde_json::Value, at_ms: u64| {
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": { "command": "gh pr" },
            "tool_response": { "gitOperation": { "pr": operation } },
        });
        let call = HookCall::AgentHook {
            harness: claude(),
            session_id: SESSION.into(),
            event: "PostToolUse".into(),
            payload: payload.to_string(),
        };
        hook(workspace, "t1", call, at_ms);
    };
    let shared_pull = serde_json::json!({ "kind": "pull_request", "title": "Older fix", "target": "https://github.com/o/r/pull/12" });
    shared_by_agent(&mut workspace, shared_pull);
    gh(
        &mut workspace,
        serde_json::json!({ "number": 12, "action": "merged" }),
        500,
    );
    let opened = serde_json::json!({ "number": 13, "url": "https://github.com/o/r/pull/13", "action": "created" });
    gh(&mut workspace, opened, 900);
    let wrote = serde_json::json!({
        "tool_name": "Write",
        "tool_input": { "file_path": "/work/PLAN.md" },
        "tool_response": { "type": "create", "filePath": "/work/PLAN.md" },
    });
    tool_used(&mut workspace, "t1", wrote);

    let out = workspace.activity(watch);
    let Some(ActivityEvent::Loaded { entries, board, .. }) = activity(&out).pop() else {
        panic!("watching t1 loads its board");
    };
    let things: Vec<String> = board
        .shared
        .into_iter()
        .map(|thing| {
            let mut line = format!("{} by {:?}", thing.title, thing.by);
            if let SharedTarget::PullRequest {
                state, checked_ms, ..
            } = thing.target
            {
                line = format!("{line}, {state:?} seen at {checked_ms:?}");
            }
            line
        })
        .collect();
    let expected = [
        "PLAN.md by App",
        "#13 o/r by App, Open seen at Some(900)",
        "Older fix by Agent, Merged seen at Some(500)",
    ];
    assert_eq!(
        things, expected,
        "the merge is seen on the agent's own link by its number"
    );
    let shared_lines: Vec<(String, Author)> = entries
        .into_iter()
        .filter_map(|entry| match entry.kind {
            ActivityKind::Shared { title, .. } => Some((title, entry.author)),
            _ => None,
        })
        .collect();
    let expected_lines = vec![
        ("Older fix".to_string(), Author::Agent),
        ("#13 o/r".to_string(), Author::App),
        ("PLAN.md".to_string(), Author::App),
    ];
    assert_eq!(
        shared_lines, expected_lines,
        "a merge changes the thing in place, with no line of its own"
    );
}

#[test]
fn a_compacted_session_gets_its_now_line_and_its_own_notes_back_and_nothing_else_gets_any() {
    let mut workspace = workspace();
    noted_in(
        &mut workspace,
        "t1",
        OTHER_SESSION,
        "From the session before",
    );
    session_starts(&mut workspace, "t1", SESSION);
    let (context, _) = workspace.session_context(&id("t1"), &claude(), SESSION, "startup", 0);
    assert_eq!(context, None, "a new session is handed nothing");
    now_set(&mut workspace, "t1", "Fixing the logo");
    noted(&mut workspace, "t1", "Found the cause");
    noted(&mut workspace, "t1", "Planned the fix");
    let (resumed, _) = workspace.session_context(&id("t1"), &claude(), SESSION, "resume", 0);
    assert_eq!(
        resumed, None,
        "a resume keeps its own conversation, so it is handed nothing"
    );
    let (context, _) = workspace.session_context(&id("t1"), &claude(), SESSION, "compact", 0);
    let context = context.unwrap();
    assert!(context.contains("Fixing the logo"), "{context}");
    assert!(context.contains("Planned the fix"), "{context}");
    assert!(context.contains("Found the cause"), "{context}");
    assert!(
        !context.contains("From the session before"),
        "only this session's own notes come back"
    );
    let unknown = HarnessId("other".into());
    let (refused, _) = workspace.session_context(&id("t1"), &unknown, SESSION, "compact", 0);
    assert_eq!(
        refused, None,
        "an agent the app does not know is handed nothing"
    );
}

#[test]
fn a_stop_after_real_work_with_no_note_is_asked_for_one_once_per_stretch() {
    let mut workspace = workspace();
    let edit = |workspace: &mut Workspace, path: &str| {
        let payload =
            serde_json::json!({ "tool_name": "Edit", "tool_input": { "file_path": path } });
        tool_used(workspace, "t1", payload);
    };
    for _ in 0..3 {
        ran(&mut workspace, "t1", "cargo test");
    }
    let nudge = workspace.stop_nudge(&id("t1"), &claude(), SESSION);
    assert!(nudge.is_some_and(|nudge| nudge.contains("took 3 steps")));

    session_starts(&mut workspace, "t1", SESSION);
    edit(&mut workspace, "/work/tacos/src/draw.rs");
    noted(&mut workspace, "t1", "Found the cause");
    assert_eq!(
        workspace.stop_nudge(&id("t1"), &claude(), SESSION),
        None,
        "the change before the note is the note's"
    );
    edit(&mut workspace, "/work/tacos/src/logo.rs");
    let nudge = workspace.stop_nudge(&id("t1"), &claude(), SESSION).unwrap();
    assert!(
        nudge.contains("changed src/logo.rs,"),
        "only the open stretch counts: {nudge}"
    );
    let replaced = "223e4567-e89b-12d3-a456-426614174000";
    assert_eq!(
        workspace.stop_nudge(&id("t1"), &claude(), replaced),
        None,
        "a session that is not the terminal's is not asked"
    );
    let before_the_ask = stretches(&mut workspace, "t1").len();

    workspace.asked_for_note(&id("t1"), &claude(), SESSION, 0);
    noted(&mut workspace, "t1", "Drew the logo as shapes");
    let lines = stretches(&mut workspace, "t1");
    assert_eq!(
        lines.len(),
        before_the_ask + 2,
        "asking records nothing by itself"
    );
    let tail = &lines[lines.len() - 3..];
    assert_eq!(
        tail,
        ["step 5 in 5", "AskedForNote", "note in 5"],
        "the ask leaves the stretch for the note"
    );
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

#[test]
fn closing_a_terminal_and_relaunching_delete_no_session_log_and_old_terminal_files_go() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    prompted(&mut workspace, "t1", SESSION, None, "kept");
    disk.terminal_files.lock().unwrap().push("t1.jsonl".into());
    let holds_the_session = |disk: &Disk| disk.activity_sessions().contains(&key(SESSION));

    exited(&mut workspace, "t1");
    assert!(holds_the_session(&disk));
    workspace.flush(1_000);
    launched(&disk);
    assert!(holds_the_session(&disk));
    assert!(disk.terminal_files.lock().unwrap().is_empty());

    let mut fresh = Workspace::new(Options {
        restore_on_launch: false,
        ..options_on(&disk, 100)
    });
    fresh.start(0);
    assert!(holds_the_session(&disk));
}

#[test]
fn a_log_untouched_for_30_days_goes_unless_it_is_an_open_terminals_newest_session() {
    let id_of = |letter: char| format!("{letter}23e4567-e89b-12d3-a456-426614174000");
    let (a, b, c, d, e) = (
        key(&id_of('a')),
        key(&id_of('b')),
        key(&id_of('c')),
        key(&id_of('d')),
        key(&id_of('e')),
    );
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    ask(
        &mut workspace,
        WorkspaceRequest::OpenTerminal { file: None },
    );
    prompted(&mut workspace, "t1", &id_of('a'), None, "a");
    prompted(&mut workspace, "t1", &id_of('d'), None, "d");
    prompted(&mut workspace, "t1", &id_of('b'), None, "b");
    prompted(&mut workspace, "t2", &id_of('c'), None, "c");
    exited(&mut workspace, "t2");
    workspace.flush(1_000);
    // the clone writes to the same disk: e has a log and no write time, a has a state file too
    let mut same_disk = disk.clone();
    same_disk.append_log(&e, "{}");
    same_disk.write_state(&a, "{}");
    for old in [&a, &b, &c] {
        disk.set_written(old, 0);
    }
    // one millisecond short of old at the launch below, and old a day later
    disk.set_written(&d, 1);
    let stored_sessions = || {
        let mut sessions = disk.activity_sessions();
        sessions.sort();
        sessions
    };

    let launch = KEPT_LOG_MS + 1;
    let mut relaunched = Workspace::new(options_on(&disk, 0));
    relaunched.start(launch);
    assert_eq!(stored_sessions(), vec![b.clone(), d.clone(), e.clone()]);
    assert_eq!(logged(&mut relaunched, "t1"), vec!["d", "b"]);

    let next_day = launch + SWEEP_EVERY_MS;
    relaunched.tick(next_day);
    assert_eq!(stored_sessions(), vec![b.clone(), e.clone()]);
    assert_eq!(logged(&mut relaunched, "t1"), vec!["b"]);
    relaunched.tick(next_day + 2_000);
    let saved = disk.text().unwrap();
    assert!(!saved.contains(&id_of('d')), "the save drops it too");

    // a write time ahead of the clock deletes nothing
    let second_sweep = launch + 2 * SWEEP_EVERY_MS;
    disk.set_written(&e, second_sweep + 10);
    relaunched.tick(second_sweep);
    assert_eq!(stored_sessions(), vec![b.clone(), e.clone()]);

    // a quit in progress sweeps nothing
    disk.set_written(&e, 0);
    relaunched.freeze();
    relaunched.tick(launch + 3 * SWEEP_EVERY_MS);
    assert_eq!(stored_sessions(), vec![b, e]);
}

#[test]
fn a_failed_restore_deletes_no_log_for_the_whole_run() {
    let unreadable = Disk::holding("not a save");
    let mut same_disk = unreadable.clone();
    same_disk.append_log(&key(SESSION), "{}");
    unreadable.set_written(&key(SESSION), 0);

    let launch = KEPT_LOG_MS + 1;
    let mut workspace = Workspace::new(options_on(&unreadable, 0));
    workspace.start(launch);
    workspace.tick(launch + SWEEP_EVERY_MS);
    assert_eq!(unreadable.activity_sessions(), vec![key(SESSION)]);
}

fn agent_hook(
    workspace: &mut Workspace,
    terminal: &str,
    event: &str,
    payload: serde_json::Value,
) -> Vec<Outbound> {
    let call = HookCall::AgentHook {
        harness: claude(),
        session_id: SESSION.into(),
        event: event.into(),
        payload: payload.to_string(),
    };
    hook(workspace, terminal, call, 0)
}

fn last_agent_map(out: &[Outbound]) -> AgentMap {
    let maps = out.iter().filter_map(|outbound| match outbound {
        Outbound::AgentMap(map) => Some(map.clone()),
        _ => None,
    });
    let sent: Vec<AgentMap> = maps.collect();
    assert!(sent.len() <= 1, "at most one map for one input");
    sent.into_iter().next().expect("a map was sent")
}

#[test]
fn a_subagents_hooks_reach_the_window_and_the_saved_map() {
    let disk = Disk::default();
    let (mut workspace, _) = launched(&disk);
    let call = serde_json::json!({
        "tool_name": "Agent",
        "tool_use_id": "toolu_1",
        "tool_input": { "description": "probe", "prompt": "look around" },
    });
    agent_hook(&mut workspace, "t1", "PreToolUse", call);
    let start = serde_json::json!({ "agent_id": "a1", "agent_type": "general-purpose" });
    let out = agent_hook(&mut workspace, "t1", "SubagentStart", start);

    let sent = last_agent_map(&out);
    let subagent = &sent.agents[0].subagents[0];
    assert_eq!(subagent.description.as_deref(), Some("probe"));
    assert!(subagent.running);
    assert!(disk.read_agent_map().is_some());

    let saved_before = disk.read_agent_map();
    let step = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": { "command": "ls" },
        "agent_id": "a1",
    });
    let stepped_out = agent_hook(&mut workspace, "t1", "PostToolUse", step);
    assert_eq!(last_agent_map(&stepped_out).agents[0].subagents[0].steps, 1);
    assert_eq!(disk.read_agent_map(), saved_before);

    agent_starts(&mut workspace, "t1");
    let replaced = session_starts(&mut workspace, "t1", "another-session");
    assert!(!last_agent_map(&replaced).agents[0].subagents[0].running);

    workspace.flush(1_000);
    let (mut quitting, _) = launched(&disk);
    quitting.freeze();
    let quit_out = exited(&mut quitting, "t1");
    assert!(
        !quit_out
            .iter()
            .any(|out| matches!(out, Outbound::AgentMap(_)))
    );
    let kept = disk.read_agent_map().expect("the saved map stays");
    assert!(kept.contains("\"id\":\"a1\""));

    let mut relaunched = Workspace::new(options_on(&disk, 0));
    let relaunch_out = relaunched.start(0);
    let restored = last_agent_map(&relaunch_out);
    assert!(!restored.agents[0].subagents[0].running);

    let closed = exited(&mut relaunched, "t1");
    assert!(last_agent_map(&closed).agents.is_empty());

    let mut pair = super::workspace();
    ask(&mut pair, WorkspaceRequest::OpenTerminal { file: None });
    let posted = |event: &str, payload: serde_json::Value| HookCall::AgentHook {
        harness: claude(),
        session_id: SESSION.into(),
        event: event.into(),
        payload: payload.to_string(),
    };
    let prompt = r#"<cross-session-message from="uds:/tmp/cc-socks/101.sock" from-name="code-a">
Ready for review.
</cross-session-message>"#;
    let receipt = posted("UserPromptSubmit", serde_json::json!({ "prompt": prompt }));
    hook_from(&mut pair, "t2", vec![202, 2], receipt, 0);
    let send = posted(
        "PostToolUse",
        serde_json::json!({
            "tool_name": "SendMessage",
            "tool_input": { "to": "uds:/tmp/cc-socks/202.sock", "message": "Ready for review." },
            "tool_response": { "success": true },
        }),
    );
    let sent_out = hook_from(&mut pair, "t1", vec![101, 1], send, 10);
    let talks = last_agent_map(&sent_out).talks;
    assert_eq!(talks.len(), 1);
    assert_eq!(talks[0].terminal, id("t1"));
    assert_eq!(talks[0].peer, MapPeer::Terminal(id("t2")));
    assert_eq!(talks[0].messages.len(), 1);
}
