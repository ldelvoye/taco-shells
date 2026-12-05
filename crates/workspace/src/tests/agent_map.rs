use taco_protocol::{AgentMap, HookCall, MapPeer, WorkspaceRequest};

use super::*;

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
