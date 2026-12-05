use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use taco_identity::{DEVELOPMENT, Identity, PLUGIN_PROGRAM, PROGRAMS_PATH, STABLE};
use taco_protocol::{APP_VARIABLE, PORT_FILE_NAME, PORT_FILE_VARIABLE};
use taco_smoke::driver::Driver;

use crate::Smoke;

const PLUGIN_TOOLS: [&str; 6] = ["draw", "find", "map", "note", "now", "share"];
const INITIALIZE_ID: u64 = 1;
const TOOLS_LIST_ID: u64 = 2;
const MAP_CALL_ID: u64 = 3;
const FIND_CALL_ID: u64 = 4;
// Smoke's settings leave Agent Activity off, and only the app says this.
const ACTIVITY_OFF_ANSWER: &str = "Agent Activity is turned off";
const ANSWER_DEADLINE: Duration = Duration::from_secs(5);
const EXIT_POLL: Duration = Duration::from_millis(5);

/// The variables one run of the plugin program is given; it gets no others.
struct Given<'a> {
    app: Option<&'a str>,
    port_file: Option<&'a Path>,
}

pub fn is_built_for_the_dev_channel(bundle: &Path) -> Result<(), String> {
    is_built_for(bundle, &DEVELOPMENT, &STABLE)
}

pub fn is_built_for_the_stable_channel(bundle: &Path) -> Result<(), String> {
    is_built_for(bundle, &STABLE, &DEVELOPMENT)
}

pub fn a_map_ask_reaches_the_app(smoke: &Smoke, _: &mut Driver) -> Result<(), String> {
    let call = json!({
        "jsonrpc": "2.0",
        "id": MAP_CALL_ID,
        "method": "tools/call",
        "params": {"name": "map", "arguments": {"action": "look"}},
    });
    let input = format!("{call}\n");
    let port_file = smoke.config.join(PORT_FILE_NAME);
    let given = Given {
        app: Some(DEVELOPMENT.agent_app_name),
        port_file: Some(&port_file),
    };
    let output = run(&smoke.app, "mcp", &given, &input)?;
    let replies = replies_in(&output)?;
    let reply = reply_with_id(&replies, MAP_CALL_ID)?;
    let answer = reply["result"]["content"][0]["text"].as_str();
    match answer {
        Some(text) if text.starts_with(ACTIVITY_OFF_ANSWER) => Ok(()),
        _ => Err(format!("the map tool answered {reply}")),
    }
}

pub fn a_find_ask_reaches_the_app(smoke: &Smoke, _: &mut Driver) -> Result<(), String> {
    let call = json!({
        "jsonrpc": "2.0",
        "id": FIND_CALL_ID,
        "method": "tools/call",
        "params": {"name": "find", "arguments": {"action": "topics"}},
    });
    let input = format!("{call}\n");
    let port_file = smoke.config.join(PORT_FILE_NAME);
    let given = Given {
        app: Some(DEVELOPMENT.agent_app_name),
        port_file: Some(&port_file),
    };
    let output = run(&smoke.app, "mcp", &given, &input)?;
    let replies = replies_in(&output)?;
    let reply = reply_with_id(&replies, FIND_CALL_ID)?;
    let answer = reply["result"]["content"][0]["text"].as_str();
    match answer {
        Some(text) if text.starts_with(ACTIVITY_OFF_ANSWER) => Ok(()),
        _ => Err(format!("the find tool answered {reply}")),
    }
}

// Lists its tools for its own app's name and none for the other's, and approves its own tool.
fn is_built_for(bundle: &Path, own: &Identity, other: &Identity) -> Result<(), String> {
    let own_name = own.agent_app_name;
    let replies = mcp_replies(bundle, Some(own_name))?;
    let initialize = reply_with_id(&replies, INITIALIZE_ID)?;
    let version = initialize["result"]["protocolVersion"].as_str();
    if version.is_none() {
        return Err(format!("initialize answered {initialize}"));
    }
    let names = tool_names(&replies)?;
    let mut expected: Vec<String> = PLUGIN_TOOLS.map(String::from).to_vec();
    expected.sort();
    if names != expected {
        return Err(format!(
            "with {APP_VARIABLE} as {own_name} it lists {names:?}"
        ));
    }

    let other_name = other.agent_app_name;
    let other_replies = mcp_replies(bundle, Some(other_name))?;
    let other_names = tool_names(&other_replies)?;
    if !other_names.is_empty() {
        return Err(format!(
            "with {APP_VARIABLE} as {other_name} it lists {other_names:?}"
        ));
    }

    let own_tool = format!("mcp__plugin_{own_name}_activity__note");
    let request = json!({"tool_name": own_tool});
    let answer = hook_answer(bundle, &request)?;
    let decision = decision_in(&answer)?;
    if decision != "allow" {
        return Err(format!("its answer for {own_tool} is {answer}"));
    }
    Ok(())
}

fn mcp_replies(bundle: &Path, app: Option<&str>) -> Result<Vec<Value>, String> {
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": INITIALIZE_ID,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "taco-smoke", "version": "0"},
        },
    });
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let tools_list = json!({"jsonrpc": "2.0", "id": TOOLS_LIST_ID, "method": "tools/list"});
    let input = format!("{initialize}\n{initialized}\n{tools_list}\n");

    let given = Given {
        app,
        port_file: None,
    };
    let output = run(bundle, "mcp", &given, &input)?;
    replies_in(&output)
}

fn replies_in(output: &str) -> Result<Vec<Value>, String> {
    let mut replies = Vec::new();
    for line in output.lines() {
        let reply = serde_json::from_str::<Value>(line)
            .map_err(|error| format!("it wrote a line that is not JSON ({error}): {line}"))?;
        replies.push(reply);
    }
    Ok(replies)
}

fn reply_with_id(replies: &[Value], id: u64) -> Result<&Value, String> {
    let found = replies.iter().find(|reply| reply["id"] == id);
    match found {
        Some(reply) => Ok(reply),
        None => Err(format!("it sent no reply to request {id}")),
    }
}

fn tool_names(replies: &[Value]) -> Result<Vec<String>, String> {
    let reply = reply_with_id(replies, TOOLS_LIST_ID)?;
    let Some(tools) = reply["result"]["tools"].as_array() else {
        return Err(format!("tools/list answered {reply}"));
    };

    let mut names = Vec::new();
    for tool in tools {
        let Some(name) = tool["name"].as_str() else {
            return Err(format!("a listed tool has no name: {tool}"));
        };
        names.push(name.to_string());
    }
    names.sort();
    Ok(names)
}

fn hook_answer(bundle: &Path, input: &Value) -> Result<String, String> {
    let given = Given {
        app: None,
        port_file: None,
    };
    run(bundle, "allow", &given, &input.to_string())
}

fn decision_in(answer: &str) -> Result<String, String> {
    let parsed = serde_json::from_str::<Value>(answer)
        .map_err(|error| format!("its answer is not JSON ({error}): {answer}"))?;
    let decision = parsed["hookSpecificOutput"]["permissionDecision"].as_str();
    match decision {
        Some(decision) => Ok(decision.to_string()),
        None => Err(format!("its answer carries no decision: {answer}")),
    }
}

fn run(bundle: &Path, mode: &str, given: &Given, input: &str) -> Result<String, String> {
    let programs = bundle.join(PROGRAMS_PATH);
    let program = programs.join(PLUGIN_PROGRAM);
    let mut command = Command::new(&program);
    command.arg(mode);
    // Smoke runs inside agents' sessions, whose Claude Code variables would otherwise change the answer.
    command.env_clear();
    if let Some(app) = given.app {
        command.env(APP_VARIABLE, app);
    }
    if let Some(port_file) = given.port_file {
        command.env(PORT_FILE_VARIABLE, port_file);
    }
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::inherit());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", program.display()))?;

    let Some(mut stdin) = child.stdin.take() else {
        return Err("its stdin was not piped".to_string());
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Err("its stdout was not piped".to_string());
    };
    let written = stdin.write_all(input.as_bytes());
    // The program ends only when its stdin closes.
    drop(stdin);
    if let Err(error) = written {
        abandon(&mut child);
        return Err(format!("could not write to {mode}: {error}"));
    }

    let deadline = Instant::now() + ANSWER_DEADLINE;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let read = stdout.read_to_string(&mut text);
        let _ = sender.send(read.map(|_| text));
    });
    let received = receiver.recv_timeout(ANSWER_DEADLINE);
    let text = match received {
        Ok(Ok(text)) => text,
        Ok(Err(error)) => {
            abandon(&mut child);
            return Err(format!("could not read what {mode} wrote: {error}"));
        }
        Err(_) => {
            abandon(&mut child);
            return Err(format!(
                "{mode} wrote nothing to the end within {} s",
                ANSWER_DEADLINE.as_secs()
            ));
        }
    };

    let status = loop {
        let exited = child
            .try_wait()
            .map_err(|error| format!("could not wait for {mode}: {error}"))?;
        if let Some(status) = exited {
            break status;
        }
        if Instant::now() >= deadline {
            abandon(&mut child);
            return Err(format!(
                "{mode} did not exit within {} s",
                ANSWER_DEADLINE.as_secs()
            ));
        }
        thread::sleep(EXIT_POLL);
    };
    if !status.success() {
        return Err(format!("{mode} ended with {status}"));
    }
    Ok(text)
}

fn abandon(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
