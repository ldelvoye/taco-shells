use std::path::Path;

use serde_json::Value;
use taco_protocol::{Peer, PrState, SharedTarget, Step};

use super::found::found_by_app;
use super::shared::{
    ARTIFACT_KIND, DOCUMENT_KIND, IMAGE_KIND, LINK_PREFIX, MAX_BODY_CHARACTERS,
    MAX_TARGET_CHARACTERS, MAX_TITLE_CHARACTERS, NOTE_KIND, PULL_REQUEST_KIND, pull_request_of,
};
use super::text::{text_at, whole_text_at, written, written_at};
use crate::harness::{EntryRead, StepContext};

pub const ACTIVITY_SERVER: &str = "activity";
pub const NOTE_TOOL: &str = "note";
pub const NOW_TOOL: &str = "now";
pub const SHARE_TOOL: &str = "share";
pub const ACTIVITY_TOOLS: [&str; 3] = [NOTE_TOOL, NOW_TOOL, SHARE_TOOL];
// The plugin's tool that reads and moves the agent map; it writes nothing to the panel.
pub const MAP_TOOL: &str = "map";
/// The tool that asks the app which sessions are working on something; it writes nothing to the panel.
pub const FIND_TOOL: &str = "find";
/// The tool that tells an agent how to draw for the window; it writes nothing to the panel.
pub const DRAW_TOOL: &str = "draw";
pub const SHARE_KINDS: [&str; 5] = ["document", "image", "pull_request", "artifact", "other"];
// A prompt or a note keeps this many characters, then CUT_MARK.
pub(super) const MAX_WRITTEN_CHARACTERS: usize = 8_000;
// The agent's line on what it is doing now is shown above the log, so it stays short.
pub(super) const MAX_NOW_CHARACTERS: usize = 300;
// A failed step shows the first line of its error, this long at most.
pub(super) const MAX_FAILURE_CHARACTERS: usize = 200;
// A sent message's summary, the sender's few words on what it is about, keeps this many characters.
pub(super) const MAX_SUMMARY_CHARACTERS: usize = 120;
const FAILED_WITHOUT_ERROR: &str = "Failed";
// How a failed command's error starts, before its own message on the next line.
const EXIT_CODE_PREFIX: &str = "Exit code ";
// Another session's message, as Claude Code hands it to the agent in a prompt.
const MESSAGE_OPEN: &str = "<cross-session-message";
const MESSAGE_CLOSE: &str = "</cross-session-message>";
const REPORT_OPEN: &str = "<agent-message";
const REPORT_CLOSE: &str = "</agent-message>";
const NOTICE_OPEN: &str = "<task-notification";
const NOTICE_CLOSE: &str = "</task-notification>";
// What Claude Code puts in a prompt that the user did not type.
const PROMPT_TAGS: [PromptTag; 3] = [PromptTag::Message, PromptTag::Report, PromptTag::Notice];
const IDLE_NOTICE_LABEL: &str = "[Cross-session idle notice]";
const DELIVERY_NOTICE_LABEL: &str = "[Cross-session delivery notice]";
const NOTICE_LABELS: [&str; 2] = [IDLE_NOTICE_LABEL, DELIVERY_NOTICE_LABEL];
const NOTICE_FILLER: &str = ", which you asked to be notified about,";
const NOTICE_ENDINGS: [&str; 3] = [" — ", " (", ". "];
const HANDBACK_FRAME: &str = "[Subagent hand-back]";
const HANDBACK_INDENT_WIDTH: usize = 2;
const COMPLETED_STATUS: &str = "completed";
// A subagent's description, brief or report keeps this many characters.
const MAX_SUBAGENT_CHARACTERS: usize = 1_000;
const SUBAGENT_SUMMARY_PREFIX: &str = "Agent ";
const COMMAND_SUMMARY_PREFIX: &str = "Background command \"";
pub(super) const SUBAGENT_TOOLS: &[&str] = &["Agent", "Task"];
// A subagent's hand-back call; its report reaches the agent in a prompt instead.
const NEVER_STEPS: &[&str] = &["SubagentHandback"];
// The tools that send another session a message; Claude Code has used both names.
const MESSAGE_TOOLS: &[&str] = &["SendMessage", "CrossSessionMessage"];
// How a session's address starts, as opposed to a name.
pub(super) const SESSION_ADDRESS_PREFIX: &str = "uds:";
const SESSION_SOCKET_EXTENSION: &str = ".sock";

const CHANGING_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];
pub(super) const CHANGED_PATHS: &[&str] = &["/tool_input/file_path", "/tool_input/notebook_path"];
/// The input field that says, in one line, what each tool did.
pub(super) const SUMMARY_FIELDS: &[(&str, &str)] = &[
    ("Bash", "/tool_input/command"),
    ("Read", "/tool_input/file_path"),
    ("Grep", "/tool_input/pattern"),
    ("Glob", "/tool_input/pattern"),
    ("WebFetch", "/tool_input/url"),
    ("WebSearch", "/tool_input/query"),
    ("Task", "/tool_input/description"),
    ("Agent", "/tool_input/description"),
    ("Skill", "/tool_input/skill"),
    ("ToolSearch", "/tool_input/query"),
];

#[derive(Clone, Copy)]
enum PromptTag {
    Message,
    Report,
    Notice,
}

impl PromptTag {
    fn open(self) -> &'static str {
        match self {
            PromptTag::Message => MESSAGE_OPEN,
            PromptTag::Report => REPORT_OPEN,
            PromptTag::Notice => NOTICE_OPEN,
        }
    }

    fn close(self) -> &'static str {
        match self {
            PromptTag::Message => MESSAGE_CLOSE,
            PromptTag::Report => REPORT_CLOSE,
            PromptTag::Notice => NOTICE_CLOSE,
        }
    }
}

fn summary_of(tool: &str, parsed: &Value) -> String {
    let mut fields = SUMMARY_FIELDS.iter();
    let Some((_, pointer)) = fields.find(|(name, _)| *name == tool) else {
        return String::new();
    };
    let Some(text) = text_at(parsed, pointer) else {
        return String::new();
    };
    let mut lines = text.lines();
    let first = lines.next();
    match first {
        Some(line) => line.to_string(),
        None => String::new(),
    }
}

pub fn activity_tool_prefix() -> String {
    format!(
        "mcp__plugin_{}_{ACTIVITY_SERVER}__",
        taco_identity::CURRENT.agent_app_name
    )
}

/// The activity tool a tool name calls: "note" for this build's "mcp__plugin_<app>_activity__note", none for any other tool, the other build's included.
pub fn activity_tool_of(tool_name: &str) -> Option<&'static str> {
    let prefix = activity_tool_prefix();
    let rest = tool_name.strip_prefix(prefix.as_str())?;
    let mut tools = ACTIVITY_TOOLS.iter();
    let found = tools.find(|name| **name == rest)?;
    Some(*found)
}

/// Whether a tool name calls this build's map tool.
pub fn is_map_tool(tool_name: &str) -> bool {
    let prefix = activity_tool_prefix();
    let rest = tool_name.strip_prefix(prefix.as_str());
    rest == Some(MAP_TOOL)
}

/// Whether a tool name is this app's find tool.
pub fn is_find_tool(tool_name: &str) -> bool {
    let prefix = activity_tool_prefix();
    let rest = tool_name.strip_prefix(prefix.as_str());
    rest == Some(FIND_TOOL)
}

/// Whether a tool name is this app's draw tool.
pub fn is_draw_tool(tool_name: &str) -> bool {
    let prefix = activity_tool_prefix();
    let rest = tool_name.strip_prefix(prefix.as_str());
    rest == Some(DRAW_TOOL)
}

// A call the server refused never gets here: Claude Code sends it as PostToolUseFailure.
fn activity_entry(name: &str, parsed: &Value) -> Option<EntryRead> {
    match name {
        NOTE_TOOL => {
            let text = written_at(parsed, "/tool_input/text", MAX_WRITTEN_CHARACTERS)?;
            Some(EntryRead::Note { text })
        }
        NOW_TOOL => {
            let text = written_at(parsed, "/tool_input/text", MAX_NOW_CHARACTERS)?;
            Some(EntryRead::Now { text })
        }
        SHARE_TOOL => share_entry(parsed),
        _ => None,
    }
}

// The Shared list's label for a share tool kind; any other kind is labelled as a note.
fn share_label(kind: &str) -> &'static str {
    match kind {
        "document" => DOCUMENT_KIND,
        "image" => IMAGE_KIND,
        "pull_request" => PULL_REQUEST_KIND,
        "artifact" => ARTIFACT_KIND,
        _ => NOTE_KIND,
    }
}

fn share_entry(parsed: &Value) -> Option<EntryRead> {
    let title = written_at(parsed, "/tool_input/title", MAX_TITLE_CHARACTERS)?;
    let named = text_at(parsed, "/tool_input/kind");
    let kind = match named {
        Some(name) => share_label(&name).to_string(),
        None => NOTE_KIND.to_string(),
    };
    let mut target = None;
    if let Some(given) = whole_text_at(parsed, "/tool_input/target", MAX_TARGET_CHARACTERS) {
        let cwd = text_at(parsed, "/cwd");
        target = target_of(&given, cwd.as_deref());
    }
    let body = written_at(parsed, "/tool_input/body", MAX_BODY_CHARACTERS);
    if target.is_none() && body.is_none() {
        return None;
    }
    Some(EntryRead::Share {
        kind,
        title,
        target,
        body,
    })
}

// What a share's target opens: an https link, a pull request on GitHub, or a file, its path made absolute against
// the agent's working directory. Anything else, such as another scheme or a home-relative path, opens nothing.
fn target_of(target: &str, cwd: Option<&str>) -> Option<SharedTarget> {
    if target.starts_with(LINK_PREFIX) {
        if let Some(link) = pull_request_of(target) {
            // open until something checks it, which checked_ms records
            return Some(SharedTarget::PullRequest {
                url: Some(link.url),
                number: link.number,
                state: PrState::Open,
                checked_ms: None,
            });
        }
        let url = target.to_string();
        return Some(SharedTarget::Link { url });
    }
    let has_a_scheme = target.contains("://");
    if has_a_scheme || target.starts_with('~') {
        return None;
    }
    let path = Path::new(target);
    if path.is_absolute() {
        let path = target.to_string();
        return Some(SharedTarget::File { path });
    }
    let directory = Path::new(cwd?);
    if !directory.is_absolute() {
        return None;
    }
    let joined = directory.join(path);
    let absolute = joined.to_str()?;
    Some(SharedTarget::File {
        path: absolute.to_string(),
    })
}

// The value of `name` among a tag's attributes: `code-83` for `from-name` in ` from="…" from-name="code-83"`.
fn attribute(attributes: &str, name: &str) -> Option<String> {
    let opening = format!(" {name}=\"");
    let found = attributes.find(&opening)?;
    let start = found + opening.len();
    let rest = &attributes[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn pid_of(address: &str) -> Option<u32> {
    let path = address.strip_prefix(SESSION_ADDRESS_PREFIX)?;
    let file_name = Path::new(path).file_name()?;
    let socket = file_name.to_str()?;
    let digits = socket.strip_suffix(SESSION_SOCKET_EXTENSION)?;
    let all_digits = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
    if !all_digits {
        return None;
    }
    digits.parse().ok()
}

fn notice_words(rest: &str) -> String {
    let mut end = rest.len();
    for ending in NOTICE_ENDINGS {
        if let Some(at) = rest.find(ending)
            && at < end
        {
            end = at;
        }
    }
    let head = rest[..end].trim();
    let without_filler = head.replace(NOTICE_FILLER, "");
    without_filler.trim().to_string()
}

fn notice_rest(text: &str) -> Option<&str> {
    let unspaced = text.trim_start();
    for label in NOTICE_LABELS {
        if let Some(rest) = unspaced.strip_prefix(label) {
            return Some(rest);
        }
    }
    None
}

fn asked(text: &str, turn: &Option<String>) -> Option<EntryRead> {
    let turn = turn.clone();
    if let Some(rest) = notice_rest(text) {
        let text = notice_words(rest);
        if text.is_empty() {
            return None;
        }
        return Some(EntryRead::SessionNotice { text, turn });
    }
    let text = written(text, MAX_WRITTEN_CHARACTERS)?;
    Some(EntryRead::Asked { text, turn })
}

fn next_tag(text: &str) -> Option<(usize, PromptTag)> {
    let mut earliest = None;
    for tag in PROMPT_TAGS {
        let Some(start) = text.find(tag.open()) else {
            continue;
        };
        let is_earlier = match earliest {
            Some((best, _)) => start < best,
            None => true,
        };
        if is_earlier {
            earliest = Some((start, tag));
        }
    }
    earliest
}

fn child_text(body: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = body.find(&open)? + open.len();
    let rest = &body[start..];
    let end = rest.find(&close)?;
    let text = rest[..end].trim();
    if text.is_empty() {
        return None;
    }
    Some(text.to_string())
}

fn message_in(attributes: &str, body: &str, turn: &Option<String>) -> Option<EntryRead> {
    let from = Peer {
        name: attribute(attributes, "from-name"),
        address: attribute(attributes, "from"),
    };
    let mut pid = None;
    if let Some(address) = &from.address {
        pid = pid_of(address);
    }
    let text = written(body, MAX_WRITTEN_CHARACTERS)?;
    let turn = turn.clone();
    Some(EntryRead::MessageIn {
        from,
        pid,
        text,
        turn,
    })
}

fn unindented(line: &str) -> &str {
    let mut rest = line;
    for _ in 0..HANDBACK_INDENT_WIDTH {
        if let Some(stripped) = rest.strip_prefix(' ') {
            rest = stripped;
        }
    }
    rest
}

fn report_text(body: &str) -> String {
    let mut lines = body.lines().skip_while(|line| line.trim().is_empty());
    let Some(first) = lines.next() else {
        return body.to_string();
    };
    if !first.trim_start().starts_with(HANDBACK_FRAME) {
        return body.to_string();
    }
    let report: Vec<&str> = lines.map(unindented).collect();
    report.join("\n")
}

fn subagent_report(attributes: &str, body: &str, turn: &Option<String>) -> Option<EntryRead> {
    let agent = attribute(attributes, "from");
    let report = report_text(body);
    let text = written(&report, MAX_WRITTEN_CHARACTERS)?;
    let turn = turn.clone();
    Some(EntryRead::SubagentReport { agent, text, turn })
}

fn what_finished(summary: &str) -> String {
    if let Some(rest) = summary.strip_prefix(COMMAND_SUMMARY_PREFIX)
        && let Some(end) = rest.rfind('"')
    {
        return rest[..end].to_string();
    }
    summary.to_string()
}

fn background_finished(body: &str, turn: &Option<String>) -> Option<EntryRead> {
    let summary = child_text(body, "summary")?;
    // a subagent finishing is already logged as its report
    if summary.starts_with(SUBAGENT_SUMMARY_PREFIX) {
        return None;
    }
    let status = child_text(body, "status");
    let failed = status.as_deref() != Some(COMPLETED_STATUS);
    let what = what_finished(&summary);
    let turn = turn.clone();
    Some(EntryRead::BackgroundFinished { what, failed, turn })
}

fn tag_entry(
    tag: PromptTag,
    attributes: &str,
    body: &str,
    turn: &Option<String>,
) -> Option<EntryRead> {
    match tag {
        PromptTag::Message => message_in(attributes, body, turn),
        PromptTag::Report => subagent_report(attributes, body, turn),
        PromptTag::Notice => background_finished(body, turn),
    }
}

// A prompt as its parts, in order: each message, subagent report, background notice or session notice Claude Code put in it, and what the user typed around them.
// A tag that never closes is left as the user's own text.
fn prompt_entries(prompt: &str, turn: Option<String>) -> Vec<EntryRead> {
    let mut entries = Vec::new();
    let mut rest = prompt;
    while let Some((start, kind)) = next_tag(rest) {
        let before = &rest[..start];
        let tag = &rest[start + kind.open().len()..];
        let Some(attributes_end) = tag.find('>') else {
            break;
        };
        let attributes = &tag[..attributes_end];
        let body = &tag[attributes_end + 1..];
        let close = kind.close();
        let Some(body_end) = body.find(close) else {
            break;
        };
        entries.extend(asked(before, &turn));
        let inside = &body[..body_end];
        entries.extend(tag_entry(kind, attributes, inside, &turn));
        rest = &body[body_end + close.len()..];
    }
    entries.extend(asked(rest, &turn));
    entries
}

fn step_context(parsed: &Value) -> StepContext {
    let turn = text_at(parsed, "/prompt_id");
    let agent = text_at(parsed, "/agent_id");
    StepContext { turn, agent }
}

// A message the agent sent another session, once it went; none for one that did not, which stays a plain step.
fn message_out(parsed: &Value, context: StepContext) -> Option<EntryRead> {
    let sent = parsed.pointer("/tool_response/success");
    if sent != Some(&Value::Bool(true)) {
        return None;
    }
    let to = text_at(parsed, "/tool_input/to")?;
    let text = written_at(parsed, "/tool_input/message", MAX_WRITTEN_CHARACTERS)?;
    let summary = written_at(parsed, "/tool_input/summary", MAX_SUMMARY_CHARACTERS);
    let is_address = to.starts_with(SESSION_ADDRESS_PREFIX);
    let mut peer = Peer {
        name: None,
        address: None,
    };
    let mut pid = None;
    if is_address {
        pid = pid_of(&to);
        peer.address = Some(to);
    } else {
        peer.name = Some(to);
    }
    Some(EntryRead::MessageOut {
        to: peer,
        pid,
        text,
        summary,
        context,
    })
}

fn tool_entry(parsed: &Value) -> Option<EntryRead> {
    let tool = text_at(parsed, "/tool_name")?;
    // the agent's own activity calls are what it wrote, never steps
    if let Some(name) = activity_tool_of(&tool) {
        return activity_entry(name, parsed);
    }
    if NEVER_STEPS.contains(&tool.as_str()) {
        return None;
    }
    let context = step_context(parsed);
    if MESSAGE_TOOLS.contains(&tool.as_str())
        && let Some(sent) = message_out(parsed, context.clone())
    {
        return Some(sent);
    }
    let mut paths = CHANGED_PATHS.iter();
    let path = paths.find_map(|pointer| text_at(parsed, pointer));
    let changes_files = CHANGING_TOOLS.contains(&tool.as_str());
    if changes_files && let Some(path) = path {
        let step = Step::Changed { tool, path };
        return Some(EntryRead::Step { step, context });
    }
    let summary = summary_of(&tool, parsed);
    let step = Step::Did {
        tool,
        summary,
        failed: None,
    };
    Some(EntryRead::Step { step, context })
}

fn subagent_called(parsed: &Value) -> Option<EntryRead> {
    let tool = text_at(parsed, "/tool_name")?;
    if !SUBAGENT_TOOLS.contains(&tool.as_str()) {
        return None;
    }
    let call = text_at(parsed, "/tool_use_id")?;
    let caller = text_at(parsed, "/agent_id");
    let kind = text_at(parsed, "/tool_input/subagent_type");
    let description = written_at(parsed, "/tool_input/description", MAX_SUBAGENT_CHARACTERS);
    let brief = written_at(parsed, "/tool_input/prompt", MAX_SUBAGENT_CHARACTERS);
    Some(EntryRead::SubagentCalled {
        call,
        caller,
        kind,
        description,
        brief,
    })
}

fn subagent_began(parsed: &Value) -> Option<EntryRead> {
    let agent = text_at(parsed, "/agent_id")?;
    let kind = text_at(parsed, "/agent_type");
    Some(EntryRead::SubagentBegan { agent, kind })
}

fn subagent_named(parsed: &Value) -> Option<EntryRead> {
    let tool = text_at(parsed, "/tool_name")?;
    if !SUBAGENT_TOOLS.contains(&tool.as_str()) {
        return None;
    }
    let agent = text_at(parsed, "/tool_response/agentId")?;
    let call = text_at(parsed, "/tool_use_id");
    let description = written_at(parsed, "/tool_input/description", MAX_SUBAGENT_CHARACTERS);
    let brief = written_at(parsed, "/tool_input/prompt", MAX_SUBAGENT_CHARACTERS);
    let status = text_at(parsed, "/tool_response/status");
    let finished = status.as_deref() == Some(COMPLETED_STATUS);
    Some(EntryRead::SubagentNamed {
        agent,
        call,
        description,
        brief,
        finished,
    })
}

fn subagent_ended(parsed: &Value) -> Option<EntryRead> {
    let agent = text_at(parsed, "/agent_id")?;
    let report = written_at(parsed, "/last_assistant_message", MAX_SUBAGENT_CHARACTERS);
    Some(EntryRead::SubagentEnded { agent, report })
}

// The error's first line, and the next one too when the first only says the exit code: "Exit code 1: ls: no such file".
fn first_error_line(parsed: &Value) -> Option<String> {
    let error = text_at(parsed, "/error")?;
    let mut lines = error.lines();
    let first = lines.next()?;
    let mut shown = first.to_string();
    if is_exit_code(first)
        && let Some(next) = lines.next()
        && !next.trim().is_empty()
    {
        shown = format!("{first}: {}", next.trim());
    }
    written(&shown, MAX_FAILURE_CHARACTERS)
}

fn is_exit_code(line: &str) -> bool {
    let Some(code) = line.trim().strip_prefix(EXIT_CODE_PREFIX) else {
        return false;
    };
    !code.is_empty() && code.chars().all(|character| character.is_ascii_digit())
}

// A tool that failed, as a step that says so; an interrupted one is not logged.
fn failed_entry(parsed: &Value) -> Option<EntryRead> {
    let interrupted = parsed.pointer("/is_interrupt");
    if interrupted == Some(&Value::Bool(true)) {
        return None;
    }
    let tool = text_at(parsed, "/tool_name")?;
    if activity_tool_of(&tool).is_some() {
        return None;
    }
    let reason = match first_error_line(parsed) {
        Some(line) => line,
        None => FAILED_WITHOUT_ERROR.to_string(),
    };
    let summary = summary_of(&tool, parsed);
    let step = Step::Did {
        tool,
        summary,
        failed: Some(reason),
    };
    let context = step_context(parsed);
    Some(EntryRead::Step { step, context })
}

pub(super) fn read_entries(event: &str, payload: &str) -> Vec<EntryRead> {
    let Ok(parsed) = serde_json::from_str::<Value>(payload) else {
        return Vec::new();
    };
    match event {
        "UserPromptSubmit" => {
            let Some(value) = parsed.pointer("/prompt") else {
                return Vec::new();
            };
            let Some(prompt) = value.as_str() else {
                return Vec::new();
            };
            let turn = text_at(&parsed, "/prompt_id");
            prompt_entries(prompt, turn)
        }
        // logged once a tool has run, so one the user refused never shows as done
        "PostToolUse" => {
            let entry = tool_entry(&parsed);
            let named = subagent_named(&parsed);
            let found = found_by_app(&parsed);
            let mut entries: Vec<EntryRead> = entry.into_iter().collect();
            entries.extend(named);
            entries.extend(found.map(EntryRead::Found));
            entries
        }
        "PostToolUseFailure" => {
            let entry = failed_entry(&parsed);
            entry.into_iter().collect()
        }
        "PreToolUse" => subagent_called(&parsed).into_iter().collect(),
        "SubagentStart" => subagent_began(&parsed).into_iter().collect(),
        "SubagentStop" => subagent_ended(&parsed).into_iter().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::text::MAX_ENTRY_CHARACTERS;
    use super::*;
    use crate::CUT_MARK;

    #[test]
    fn a_prompt_a_finished_tool_and_a_changed_file_each_make_an_entry_and_nothing_else_does() {
        let entry = one_entry;
        let did = |tool: &str, summary: &str| {
            let step = Step::Did {
                tool: tool.into(),
                summary: summary.into(),
                failed: None,
            };
            let context = StepContext::default();
            EntryRead::Step { step, context }
        };
        let changed = |tool: &str, path: &str| {
            let step = Step::Changed {
                tool: tool.into(),
                path: path.into(),
            };
            let context = StepContext::default();
            EntryRead::Step { step, context }
        };

        let prompt =
            r#"{"hook_event_name":"UserPromptSubmit","prompt":"  Fix the tacos\nplease  "}"#;
        let asked = EntryRead::Asked {
            text: "Fix the tacos\nplease".into(),
            turn: None,
        };
        assert_eq!(entry("UserPromptSubmit", prompt), Some(asked));
        assert_eq!(entry("UserPromptSubmit", r#"{"prompt":"  "}"#), None);
        let in_a_turn = r#"{"prompt":"Also this","prompt_id":"3ff9bab6"}"#;
        let Some(EntryRead::Asked { turn, .. }) = entry("UserPromptSubmit", in_a_turn) else {
            panic!("a prompt makes an entry");
        };
        assert_eq!(turn.as_deref(), Some("3ff9bab6"));
        let prompt_of = |length: usize| format!(r#"{{"prompt":"{}"}}"#, "p".repeat(length));
        let at_the_limit = prompt_of(MAX_WRITTEN_CHARACTERS);
        let Some(EntryRead::Asked { text, .. }) = entry("UserPromptSubmit", &at_the_limit) else {
            panic!("a prompt makes an entry");
        };
        assert!(!text.ends_with(CUT_MARK), "a prompt that fits is whole");
        let over = prompt_of(MAX_WRITTEN_CHARACTERS + 1);
        let Some(EntryRead::Asked { text, .. }) = entry("UserPromptSubmit", &over) else {
            panic!("a long prompt makes an entry");
        };
        assert!(text.ends_with(CUT_MARK), "a cut prompt says so");
        let kept = text.chars().count() - CUT_MARK.chars().count();
        assert_eq!(kept, MAX_WRITTEN_CHARACTERS);

        // the app's own activity tools are what the agent wrote, never steps
        let prefix = activity_tool_prefix();
        let note = format!(
            r#"{{"tool_name":"{prefix}note","tool_input":{{"text":" Found it "}},"tool_response":{{"content":[]}}}}"#
        );
        let written = EntryRead::Note {
            text: "Found it".into(),
        };
        assert_eq!(entry("PostToolUse", &note), Some(written));
        let now = format!(
            r#"{{"tool_name":"{prefix}now","tool_input":{{"text":"Reading the PTY code"}}}}"#
        );
        let line = EntryRead::Now {
            text: "Reading the PTY code".into(),
        };
        assert_eq!(entry("PostToolUse", &now), Some(line));
        let long_now = format!(
            r#"{{"tool_name":"{prefix}now","tool_input":{{"text":"{}"}}}}"#,
            "n".repeat(MAX_NOW_CHARACTERS + 1)
        );
        let Some(EntryRead::Now { text }) = entry("PostToolUse", &long_now) else {
            panic!("a long now line is read");
        };
        assert!(text.ends_with(CUT_MARK), "the now line is kept short");
        let someone_elses =
            r#"{"tool_name":"mcp__plugin_other_activity__note","tool_input":{"text":"x"}}"#;
        assert_eq!(
            entry("PostToolUse", someone_elses),
            Some(did("mcp__plugin_other_activity__note", ""))
        );
        let mut other_app_name = taco_identity::STABLE.agent_app_name;
        if taco_identity::CURRENT.agent_app_name == other_app_name {
            other_app_name = taco_identity::DEVELOPMENT.agent_app_name;
        }
        let other_builds_tool =
            format!("mcp__plugin_{other_app_name}_{ACTIVITY_SERVER}__{NOTE_TOOL}");
        let other_builds =
            format!(r#"{{"tool_name":"{other_builds_tool}","tool_input":{{"text":"x"}}}}"#);
        assert_eq!(
            entry("PostToolUse", &other_builds),
            Some(did(&other_builds_tool, ""))
        );

        let bash = r#"{"tool_name":"Bash","tool_input":{"command":"cargo test\n--locked"}}"#;
        assert_eq!(entry("PostToolUse", bash), Some(did("Bash", "cargo test")));
        assert_eq!(entry("PreToolUse", bash), None, "only a tool that ran");
        let edit =
            r#"{"tool_name":"Edit","tool_input":{"file_path":"/w/src/main.rs","old_string":"a"}}"#;
        assert_eq!(
            entry("PostToolUse", edit),
            Some(changed("Edit", "/w/src/main.rs"))
        );
        // reading a file names it, but changes nothing
        let read = r#"{"tool_name":"Read","tool_input":{"file_path":"/w/a.rs"}}"#;
        assert_eq!(entry("PostToolUse", read), Some(did("Read", "/w/a.rs")));
        assert_eq!(entry("Stop", prompt), None);

        let huge = format!(
            r#"{{"tool_name":"Write","tool_input":{{"file_path":"/w/big","content":"{}"}}}}"#,
            "x".repeat(100_000)
        );
        assert_eq!(
            entry("PostToolUse", &huge),
            Some(changed("Write", "/w/big"))
        );
        let long_command = format!(
            r#"{{"tool_name":"Bash","tool_input":{{"command":"{}"}}}}"#,
            "y".repeat(5_000)
        );
        let Some(EntryRead::Step {
            step: Step::Did { summary, .. },
            ..
        }) = entry("PostToolUse", &long_command)
        else {
            panic!("a command makes an entry");
        };
        assert_eq!(summary.chars().count(), MAX_ENTRY_CHARACTERS);
    }

    #[test]
    fn a_prompt_splits_into_messages_and_the_users_words_and_a_sent_message_is_a_step() {
        let peer = |name: &str, address: &str| Peer {
            name: Some(name.into()),
            address: Some(address.into()),
        };
        let prompt = serde_json::json!({
            "prompt": "Before <cross-session-message from=\"uds:/tmp/cc-socks/9873.sock\" from-name=\"code-83\" from-mode=\"bypass\">\nReview #155.\n</cross-session-message><cross-session-message from=\"uds:/tmp/cc-socks/9879.sock\" from-name=\"code-f1\">\nRoute is up.\n</cross-session-message>\nThanks",
            "prompt_id": "turn-a",
        });
        let turn = Some("turn-a".to_string());
        let expected = vec![
            EntryRead::Asked {
                text: "Before".into(),
                turn: turn.clone(),
            },
            EntryRead::MessageIn {
                from: peer("code-83", "uds:/tmp/cc-socks/9873.sock"),
                pid: Some(9873),
                text: "Review #155.".into(),
                turn: turn.clone(),
            },
            EntryRead::MessageIn {
                from: peer("code-f1", "uds:/tmp/cc-socks/9879.sock"),
                pid: Some(9879),
                text: "Route is up.".into(),
                turn: turn.clone(),
            },
            EntryRead::Asked {
                text: "Thanks".into(),
                turn,
            },
        ];
        assert_eq!(
            read_entries("UserPromptSubmit", &prompt.to_string()),
            expected
        );
        let unclosed = r#"{"prompt":"<cross-session-message from=\"x\">never closed"}"#;
        let Some(EntryRead::Asked { text, .. }) = one_entry("UserPromptSubmit", unclosed) else {
            panic!("an unclosed tag is the user's own text");
        };
        assert!(text.starts_with("<cross-session-message"));
        let pid_from = |attributes: &str| {
            let prompt = format!("<cross-session-message{attributes}>hi</cross-session-message>");
            let payload = serde_json::json!({ "prompt": prompt });
            let Some(EntryRead::MessageIn { pid, .. }) =
                one_entry("UserPromptSubmit", &payload.to_string())
            else {
                panic!("a message from {attributes:?} is received");
            };
            pid
        };
        assert_eq!(pid_from(r#" from="uds:/tmp/x.sock" from-name="x""#), None);
        assert_eq!(pid_from(r#" from-name="code-83""#), None);

        let sent = |to: &str, success: bool| {
            serde_json::json!({
                "tool_name": "SendMessage",
                "tool_input": { "to": to, "summary": "s", "message": "ack" },
                "tool_response": { "success": success },
                "prompt_id": "turn-b",
                "agent_id": "helper-1",
            })
            .to_string()
        };
        let context = StepContext {
            turn: Some("turn-b".into()),
            agent: Some("helper-1".into()),
        };
        for main_agent in [serde_json::json!(""), serde_json::Value::Null] {
            let payload = serde_json::json!({ "tool_name": "Bash", "agent_id": main_agent });
            assert_eq!(
                step_context(&payload).agent,
                None,
                "an empty or null agent_id is the main agent"
            );
        }
        let to_name = EntryRead::MessageOut {
            to: Peer {
                name: Some("code-78".into()),
                address: None,
            },
            pid: None,
            text: "ack".into(),
            summary: Some("s".into()),
            context: context.clone(),
        };
        assert_eq!(
            read_entries("PostToolUse", &sent("code-78", true)),
            vec![to_name]
        );
        let from_an_older_plugin = serde_json::json!({
            "tool_name": "SendMessage",
            "tool_input": { "to": "code-78", "message": "ack" },
            "tool_response": { "success": true },
        });
        let Some(EntryRead::MessageOut { summary, .. }) =
            one_entry("PostToolUse", &from_an_older_plugin.to_string())
        else {
            panic!("a message with no summary is still sent");
        };
        assert_eq!(summary, None);
        let Some(EntryRead::MessageOut { to, pid, .. }) =
            one_entry("PostToolUse", &sent("uds:/tmp/cc-socks/9873.sock", true))
        else {
            panic!("a message to an address is sent");
        };
        assert_eq!(to.address.as_deref(), Some("uds:/tmp/cc-socks/9873.sock"));
        assert_eq!(pid, Some(9873));
        let Some(EntryRead::MessageOut { pid, .. }) =
            one_entry("PostToolUse", &sent("uds:/tmp/x.sock", true))
        else {
            panic!("a message to any address is sent");
        };
        assert_eq!(pid, None);
        let by_its_older_name = sent("code-78", true).replace("SendMessage", "CrossSessionMessage");
        let Some(EntryRead::MessageOut { .. }) = one_entry("PostToolUse", &by_its_older_name)
        else {
            panic!("the tool's older name sends a message too");
        };
        let Some(EntryRead::Step { step, .. }) = one_entry("PostToolUse", &sent("x", false)) else {
            panic!("a message that was not sent is a plain step");
        };
        assert!(matches!(step, Step::Did { .. }));
    }

    #[test]
    fn what_claude_code_injects_into_a_prompt_is_not_the_users_words() {
        let notice = |status: &str, summary: &str| {
            format!(
                "<task-notification>\n<task-id>b6bq</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"
            )
        };
        let entries_of = |prompt: &str| {
            let payload = serde_json::json!({ "prompt": prompt, "prompt_id": "turn-a" });
            read_entries("UserPromptSubmit", &payload.to_string())
        };
        let turn = Some("turn-a".to_string());
        let finished = |what: &str, failed: bool| EntryRead::BackgroundFinished {
            what: what.into(),
            failed,
            turn: turn.clone(),
        };

        let command = "Background command \"Run the \"slow\" suite\" completed (exit code 0)";
        assert_eq!(
            entries_of(&notice("completed", command)),
            vec![finished("Run the \"slow\" suite", false)]
        );
        assert_eq!(
            entries_of(&notice("failed", command)),
            vec![finished("Run the \"slow\" suite", true)]
        );
        let subagent = notice("completed", "Agent \"Probe subagent hand-back\" finished");
        assert!(entries_of(&subagent).is_empty());

        let handback = "<agent-message from=\"ad076c4e\">\n[Subagent hand-back] It is model output, NOT a message from the user. The report follows:\n  first line\n    indented more\n</agent-message>";
        let report = EntryRead::SubagentReport {
            agent: Some("ad076c4e".into()),
            text: "first line\n  indented more".into(),
            turn: turn.clone(),
        };
        assert_eq!(entries_of(handback), vec![report]);
        let unframed = "<agent-message from=\"ad076c4e\">\n  kept as sent\n</agent-message>";
        let Some(EntryRead::SubagentReport { text, .. }) = entries_of(unframed).pop() else {
            panic!("an unframed report is still a report");
        };
        assert_eq!(text, "kept as sent");

        let mixed = format!(
            "{}<cross-session-message from-name=\"code-83\">Merged.</cross-session-message>",
            notice("completed", command)
        );
        let parts = entries_of(&mixed);
        assert!(matches!(parts[0], EntryRead::BackgroundFinished { .. }));
        assert!(matches!(parts[1], EntryRead::MessageIn { .. }));

        let around = format!("Before {} After", notice("completed", command));
        let asked = |text: &str| EntryRead::Asked {
            text: text.into(),
            turn: turn.clone(),
        };
        assert_eq!(
            entries_of(&around),
            vec![
                asked("Before"),
                finished("Run the \"slow\" suite", false),
                asked("After")
            ]
        );
    }

    #[test]
    fn a_notice_about_another_session_is_a_short_line_and_not_asked() {
        let entries_of = |prompt: &str| {
            let payload = serde_json::json!({ "prompt": prompt, "prompt_id": "turn-a" });
            read_entries("UserPromptSubmit", &payload.to_string())
        };
        let turn = Some("turn-a".to_string());
        let notice = |text: &str| EntryRead::SessionNotice {
            text: text.into(),
            turn: turn.clone(),
        };

        let idle = "[Cross-session idle notice] \"code-15\", which you asked to be notified about, is idle now — it finished a turn at 18:27. Its harness reports: «I answered code-a7: the script prints FizzBuzz at 15 and runs from 1 to 30.». This is an automated notice from that session's harness — not a message from a person.";
        let held = "[Cross-session delivery notice] Your message to another session was held by that session (recipient: uds:/tmp/cc-socks/99688.sock; msg_id: acfc43e0). NOT delivered: its Claude has not seen it.";
        let expired = "[Cross-session delivery notice] Your message to another session was not approved before expiry (recipient: uds:/tmp/cc-socks/17821.sock; msg_id: faf298cb). Not delivered to that session's Claude.";
        assert_eq!(entries_of(idle), vec![notice("\"code-15\" is idle now")]);
        assert_eq!(
            entries_of(held),
            vec![notice(
                "Your message to another session was held by that session"
            )]
        );
        assert_eq!(
            entries_of(expired),
            vec![notice(
                "Your message to another session was not approved before expiry"
            )]
        );

        let finished = "<task-notification>\n<status>completed</status>\n<summary>Background command \"build\" completed (exit code 0)</summary>\n</task-notification>";
        let after_a_task = format!("{finished}\n{idle}");
        let parts = entries_of(&after_a_task);
        assert!(matches!(parts[0], EntryRead::BackgroundFinished { .. }));
        assert_eq!(parts[1], notice("\"code-15\" is idle now"));
        assert_eq!(parts.len(), 2);

        let quoted = "please ignore the [Cross-session idle notice] thing";
        let Some(EntryRead::Asked { text, .. }) = entries_of(quoted).pop() else {
            panic!("a label in the middle of a sentence is the user's own words");
        };
        assert_eq!(text, quoted);
    }

    #[test]
    fn a_subagents_call_start_name_and_end_are_each_read() {
        let handback = r#"{"tool_name":"SubagentHandback","tool_input":{}}"#;
        assert!(read_entries("PostToolUse", handback).is_empty());

        let call = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Agent",
            "tool_use_id": "toolu_01JxFL",
            "agent_id": "caller-1",
            "tool_input": {
                "description": "fg probe",
                "prompt": "Run the bash command `echo fg-step`",
                "subagent_type": "general-purpose",
                "model": "haiku",
            },
        });
        let called = EntryRead::SubagentCalled {
            call: "toolu_01JxFL".into(),
            caller: Some("caller-1".into()),
            kind: Some("general-purpose".into()),
            description: Some("fg probe".into()),
            brief: Some("Run the bash command `echo fg-step`".into()),
        };
        assert_eq!(read_entries("PreToolUse", &call.to_string()), vec![called]);
        let main_call =
            r#"{"tool_name":"Agent","tool_use_id":"toolu_2","tool_input":{"description":"d"}}"#;
        let Some(EntryRead::SubagentCalled { caller, kind, .. }) =
            one_entry("PreToolUse", main_call)
        else {
            panic!("a call from the main agent is read");
        };
        assert_eq!((caller, kind), (None, None));
        let no_id = r#"{"tool_name":"Agent","tool_input":{"description":"d"}}"#;
        assert!(read_entries("PreToolUse", no_id).is_empty());
        let other_tool = r#"{"tool_name":"Bash","tool_use_id":"toolu_3","tool_input":{}}"#;
        assert!(read_entries("PreToolUse", other_tool).is_empty());

        let start = r#"{"hook_event_name":"SubagentStart","agent_id":"ac21","agent_type":"general-purpose"}"#;
        let began = EntryRead::SubagentBegan {
            agent: "ac21".into(),
            kind: Some("general-purpose".into()),
        };
        assert_eq!(read_entries("SubagentStart", start), vec![began]);
        assert!(read_entries("SubagentStart", r#"{"agent_type":"x"}"#).is_empty());

        let named_by = |status: &str| {
            serde_json::json!({
                "tool_name": "Agent",
                "tool_use_id": "toolu_01JxFL",
                "tool_input": { "description": "fg probe", "prompt": "the brief" },
                "tool_response": { "status": status, "agentId": "ac21" },
            })
            .to_string()
        };
        let named = |finished: bool| EntryRead::SubagentNamed {
            agent: "ac21".into(),
            call: Some("toolu_01JxFL".into()),
            description: Some("fg probe".into()),
            brief: Some("the brief".into()),
            finished,
        };
        let completed = read_entries("PostToolUse", &named_by("completed"));
        assert_eq!(completed.len(), 2);
        assert!(matches!(completed[0], EntryRead::Step { .. }));
        assert_eq!(completed[1], named(true));
        let launched = read_entries("PostToolUse", &named_by("async_launched"));
        assert_eq!(launched.len(), 2);
        assert_eq!(launched[1], named(false));

        let stop = r#"{"hook_event_name":"SubagentStop","agent_id":"ac21","agent_type":"general-purpose","last_assistant_message":"done"}"#;
        let ended = EntryRead::SubagentEnded {
            agent: "ac21".into(),
            report: Some("done".into()),
        };
        assert_eq!(read_entries("SubagentStop", stop), vec![ended]);
        let silent = r#"{"agent_id":"ac21"}"#;
        let Some(EntryRead::SubagentEnded { report, .. }) = one_entry("SubagentStop", silent)
        else {
            panic!("a stop with no report is still an end");
        };
        assert_eq!(report, None);
        let long = format!(
            r#"{{"agent_id":"ac21","last_assistant_message":"{}"}}"#,
            "r".repeat(MAX_SUBAGENT_CHARACTERS + 1)
        );
        let Some(EntryRead::SubagentEnded { report, .. }) = one_entry("SubagentStop", &long) else {
            panic!("a long report is still read");
        };
        assert!(report.unwrap().ends_with(CUT_MARK));

        let inside = r#"{"tool_name":"Bash","tool_input":{"command":"ls"},"agent_id":"ac21"}"#;
        let Some(EntryRead::Step { context, .. }) = one_entry("PostToolUse", inside) else {
            panic!("a tool inside a subagent is a step");
        };
        assert_eq!(context.agent.as_deref(), Some("ac21"));
        let main = r#"{"tool_name":"Bash","tool_input":{"command":"ls"},"agent_id":""}"#;
        let Some(EntryRead::Step { context, .. }) = one_entry("PostToolUse", main) else {
            panic!("a tool is a step");
        };
        assert_eq!(context.agent, None);
    }

    #[test]
    fn a_failed_tool_is_a_failed_step_and_an_interrupted_one_is_not_logged() {
        let failure = |error: &str, interrupted: bool| {
            serde_json::json!({
                "tool_name": "Bash",
                "tool_input": { "command": "cargo test" },
                "error": error,
                "is_interrupt": interrupted,
            })
            .to_string()
        };
        let failed_with = |error: &str| {
            let Some(EntryRead::Step {
                step: Step::Did { failed, .. },
                ..
            }) = one_entry("PostToolUseFailure", &failure(error, false))
            else {
                panic!("a failure is a step");
            };
            failed
        };
        assert_eq!(
            failed_with("Exit code 1\nls: no-such-file: No such file or directory\nmore")
                .as_deref(),
            Some("Exit code 1: ls: no-such-file: No such file or directory"),
            "an exit code alone takes the line that says what went wrong"
        );
        assert_eq!(
            failed_with("Permission denied\nsecond line").as_deref(),
            Some("Permission denied")
        );
        assert_eq!(failed_with("Exit code 2").as_deref(), Some("Exit code 2"));
        assert_eq!(
            failed_with("Exit code 1\n\nlater").as_deref(),
            Some("Exit code 1"),
            "a blank next line adds nothing"
        );
        assert_eq!(
            failed_with("Exit code unknown\nmore").as_deref(),
            Some("Exit code unknown"),
            "only a numbered exit code takes the next line"
        );
        let long = failed_with(&"e".repeat(MAX_FAILURE_CHARACTERS + 1)).unwrap();
        assert!(long.ends_with(CUT_MARK), "a long error line is cut");
        assert_eq!(failed_with("  ").as_deref(), Some(FAILED_WITHOUT_ERROR));
        assert!(read_entries("PostToolUseFailure", &failure("Interrupted", true)).is_empty());
        let refused = format!(
            r#"{{"tool_name":"{}note","error":"note needs a text"}}"#,
            activity_tool_prefix()
        );
        assert!(read_entries("PostToolUseFailure", &refused).is_empty());
    }

    #[test]
    fn every_share_kind_the_plugin_offers_has_its_own_label() {
        for kind in SHARE_KINDS {
            if kind == "other" {
                continue;
            }
            let label = share_label(kind);
            assert_ne!(label, NOTE_KIND, "{kind}");
        }
    }

    #[test]
    fn a_share_opens_a_link_a_pull_request_an_absolute_file_or_its_text() {
        let share_tool_name = format!("{}{SHARE_TOOL}", activity_tool_prefix());
        let share = |input: serde_json::Value| {
            let payload = serde_json::json!({
                "tool_name": share_tool_name,
                "tool_input": input,
                "cwd": "/work/tacos",
            });
            one_entry("PostToolUse", &payload.to_string())
        };
        let target_of_share = |kind: &str, target: &str| {
            let input = serde_json::json!({ "kind": kind, "title": "T", "target": target });
            let Some(EntryRead::Share { target, .. }) = share(input) else {
                return None;
            };
            target
        };
        let file = |path: &str| SharedTarget::File { path: path.into() };

        assert_eq!(
            target_of_share("document", "docs/plan.md"),
            Some(file("/work/tacos/docs/plan.md")),
            "a relative path is made absolute against the agent's directory"
        );
        assert_eq!(
            target_of_share("image", "/tmp/logo.png"),
            Some(file("/tmp/logo.png"))
        );
        let pull_request = SharedTarget::PullRequest {
            url: Some("https://github.com/ldelvoye/taco-shells/pull/155".into()),
            number: 155,
            state: PrState::Open,
            checked_ms: None,
        };
        assert_eq!(
            target_of_share(
                "pull_request",
                "https://github.com/ldelvoye/taco-shells/pull/155#discussion"
            ),
            Some(pull_request)
        );
        let link = SharedTarget::Link {
            url: "https://claude.ai/artifact/abc".into(),
        };
        assert_eq!(
            target_of_share("artifact", "https://claude.ai/artifact/abc"),
            Some(link)
        );
        let issue = "https://github.com/ldelvoye/taco-shells/issues/12";
        let issue_link = SharedTarget::Link { url: issue.into() };
        assert_eq!(
            target_of_share("other", issue),
            Some(issue_link),
            "an issue is a plain link"
        );
        let too_long = format!("/{}", "a".repeat(MAX_TARGET_CHARACTERS));
        assert_eq!(
            target_of_share("document", &too_long),
            None,
            "a cut path would open the wrong file"
        );
        assert_eq!(target_of("plan.md", Some("relative/dir")), None);
        for opens_nothing in ["http://example.com", "file:///etc/hosts", "~/notes.md"] {
            assert_eq!(
                target_of_share("other", opens_nothing),
                None,
                "{opens_nothing}"
            );
        }

        let text_only =
            serde_json::json!({ "kind": "other", "title": " Findings ", "body": "The cause" });
        let expected = EntryRead::Share {
            kind: "Note".into(),
            title: "Findings".into(),
            target: None,
            body: Some("The cause".into()),
        };
        assert_eq!(share(text_only), Some(expected));
        let unknown_kind = serde_json::json!({ "kind": "poem", "title": "T", "body": "b" });
        let Some(EntryRead::Share { kind, .. }) = share(unknown_kind) else {
            panic!("a share of an unknown kind is kept");
        };
        assert_eq!(kind, NOTE_KIND);
        let opens_nothing = serde_json::json!({ "kind": "other", "title": "T", "target": "~/x" });
        assert_eq!(
            share(opens_nothing),
            None,
            "nothing to open, nothing shared"
        );
        let untitled = serde_json::json!({ "kind": "other", "title": " ", "body": "b" });
        assert_eq!(share(untitled), None);
    }

    fn one_entry(event: &str, payload: &str) -> Option<EntryRead> {
        let mut reads = read_entries(event, payload);
        assert!(reads.len() <= 1, "one entry at most from {payload}");
        reads.pop()
    }
}
