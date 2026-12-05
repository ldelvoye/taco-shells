use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use taco_protocol::{
    FoundLine, FoundSession, FoundSessions, FoundTopic, FoundTopics, LineFrom, TerminalId,
};

use crate::history::SessionKey;

pub(crate) const MAX_SESSIONS: usize = 20;
pub(crate) const MAX_LINES: usize = 3;
pub(crate) const MAX_LINE_CHARACTERS: usize = 240;
pub(crate) const MAX_TOPICS: usize = 50;
pub(crate) const SHORT_SEARCH: &str = "search needs at least two characters";
const CHARACTERS_BEFORE_MATCH: usize = 60;
const ELLIPSIS: &str = "…";
// Words shaped like a ticket key that are not one: "UTF-8", "SHA-256".
const NOT_TICKETS: [&str; 16] = [
    "UTF", "SHA", "ISO", "MD", "GPT", "HTTP", "AES", "RSA", "UTC", "X86", "COVID", "RFC", "ES",
    "TLS", "SSL", "UTF8",
];
const PULL_REQUEST_LINK: &str = "https://github.com/";

/// One thing a session wrote that a lookup may read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Written {
    pub at_ms: Option<u64>,
    pub from: LineFrom,
    pub text: String,
}

/// One session as a lookup reads it: what it answers with, and what the session wrote.
pub(crate) struct ReadSession {
    pub found: FoundSession,
    pub written: Vec<Written>,
}

/// How new a line is, for sorting: its time, or the largest there is for an untimed line (the task line, the row name).
type Newness = u64;

struct Mentions {
    topic: String,
    newest: Newness,
    sessions: Vec<(Newness, FoundSession)>,
}

/// Whether this asker may read this session's log. Every lookup asks here and nowhere else, and every session is readable.
pub(crate) fn may_read(
    _asker: Option<&TerminalId>,
    _session: &SessionKey,
    _terminal: Option<&TerminalId>,
) -> bool {
    true
}

/// The lines that contain `needle`, ignoring case: newest first and cut to fit, with how many were left out.
pub(crate) fn matching_lines(written: &[Written], needle: &str) -> (Vec<FoundLine>, u32) {
    let needle_lower = lowercase(needle);
    let ordered = newest_first(written);
    let mut matching = Vec::new();
    for line in ordered {
        let text_lower = lowercase(&line.text);
        if text_lower.contains(&needle_lower) {
            matching.push(line);
        }
    }
    let left_out = matching.len().saturating_sub(MAX_LINES);
    matching.truncate(MAX_LINES);
    let mut lines = Vec::new();
    for line in matching {
        let text = cut_around(&line.text, needle);
        let found = FoundLine {
            at_ms: line.at_ms,
            from: line.from,
            text,
        };
        lines.push(found);
    }
    let more = count(left_out);
    (lines, more)
}

/// The ticket ids and pull requests a text mentions, each once, in the order met.
pub(crate) fn topics_in(text: &str) -> Vec<String> {
    let mut found = ticket_keys(text);
    let links = pull_request_links(text);
    found.extend(links);
    found.sort_by_key(|(position, _)| *position);
    let mut met = BTreeSet::new();
    let mut topics: Vec<String> = Vec::new();
    for (_, topic) in found {
        let is_new = met.insert(topic.clone());
        if is_new {
            topics.push(topic);
        }
    }
    topics
}

/// The text cut to `MAX_LINE_CHARACTERS` around its first match of `needle`, with an ellipsis where it was cut.
pub(crate) fn cut_around(text: &str, needle: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let total = characters.len();
    if total <= MAX_LINE_CHARACTERS {
        return text.to_string();
    }
    let mut earliest = 0;
    if let Some(found) = match_start(text, needle) {
        earliest = found.saturating_sub(CHARACTERS_BEFORE_MATCH);
    }
    let last_start = total - MAX_LINE_CHARACTERS;
    let start = earliest.min(last_start);
    let end = start + MAX_LINE_CHARACTERS;
    let kept = &characters[start..end];
    let window: String = kept.iter().collect();
    let mut cut = String::new();
    if start > 0 {
        cut.push_str(ELLIPSIS);
    }
    cut.push_str(&window);
    if end < total {
        cut.push_str(ELLIPSIS);
    }
    cut
}

pub(crate) fn search(read: Vec<ReadSession>, needle: &str) -> FoundSessions {
    let mut found = Vec::new();
    for session in read {
        let (lines, more_lines) = matching_lines(&session.written, needle);
        let Some(newest) = lines.first() else {
            continue;
        };
        let key = newness(newest.at_ms);
        let mut result = session.found;
        result.lines = lines;
        result.more_lines = more_lines;
        found.push((key, result));
    }
    found.sort_by_key(|(key, _)| Reverse(*key));
    let left_out = found.len().saturating_sub(MAX_SESSIONS);
    found.truncate(MAX_SESSIONS);
    let kept = found.into_iter().map(|(_, session)| session);
    let sessions = kept.collect();
    let more = count(left_out);
    FoundSessions { sessions, more }
}

pub(crate) fn topics(read: Vec<ReadSession>, text: Option<&str>) -> FoundTopics {
    let mut wanted = None;
    if let Some(text) = text {
        wanted = Some(lowercase(text));
    }
    let mut by_topic: BTreeMap<String, Mentions> = BTreeMap::new();
    for session in read {
        mention_topics(&mut by_topic, &session, wanted.as_deref());
    }
    newest_topics(by_topic)
}

fn mention_topics(
    by_topic: &mut BTreeMap<String, Mentions>,
    session: &ReadSession,
    wanted: Option<&str>,
) {
    let ordered = newest_first(&session.written);
    let mut met_here = BTreeSet::new();
    for line in ordered {
        let found_topics = topics_in(&line.text);
        for topic in found_topics {
            if met_here.contains(&topic) {
                continue;
            }
            let topic_lower = lowercase(&topic);
            let is_wanted = match wanted {
                Some(wanted) => topic_lower.contains(wanted),
                None => true,
            };
            if !is_wanted {
                continue;
            }
            met_here.insert(topic.clone());
            let as_written = written_form(&topic);
            let cut = cut_around(&line.text, &as_written);
            let newest_line = FoundLine {
                at_ms: line.at_ms,
                from: line.from,
                text: cut,
            };
            let mut found = session.found.clone();
            found.lines = vec![newest_line];
            let key = newness(line.at_ms);
            mention(by_topic, topic, key, found);
        }
    }
}

fn newest_topics(by_topic: BTreeMap<String, Mentions>) -> FoundTopics {
    let mut mentioned: Vec<Mentions> = by_topic.into_values().collect();
    mentioned.sort_by_key(|mentions| Reverse(mentions.newest));
    let left_out = mentioned.len().saturating_sub(MAX_TOPICS);
    mentioned.truncate(MAX_TOPICS);
    let mut topics = Vec::new();
    for mut mentions in mentioned {
        mentions.sessions.sort_by_key(|(key, _)| Reverse(*key));
        let found = mentions.sessions.into_iter().map(|(_, session)| session);
        let sessions = found.collect();
        let topic = FoundTopic {
            topic: mentions.topic,
            sessions,
        };
        topics.push(topic);
    }
    let more = count(left_out);
    FoundTopics { topics, more }
}

fn mention(
    by_topic: &mut BTreeMap<String, Mentions>,
    topic: String,
    key: Newness,
    session: FoundSession,
) {
    let Some(mentions) = by_topic.get_mut(&topic) else {
        let first = Mentions {
            topic: topic.clone(),
            newest: key,
            sessions: vec![(key, session)],
        };
        by_topic.insert(topic, first);
        return;
    };
    if key > mentions.newest {
        mentions.newest = key;
    }
    mentions.sessions.push((key, session));
}

// A pull request's topic, "owner/repo#7", as its link spells it in a line: "owner/repo/pull/7".
fn written_form(topic: &str) -> String {
    topic.replace('#', "/pull/")
}

fn newness(at_ms: Option<u64>) -> Newness {
    at_ms.unwrap_or(u64::MAX)
}

fn newest_first(written: &[Written]) -> Vec<&Written> {
    let latest_first = written.iter().rev();
    let mut ordered: Vec<&Written> = latest_first.collect();
    ordered.sort_by_key(|line| Reverse(newness(line.at_ms)));
    ordered
}

fn count(left_out: usize) -> u32 {
    let counted = u32::try_from(left_out);
    counted.unwrap_or(u32::MAX)
}

fn lowercase(text: &str) -> String {
    let lowered = text.chars().flat_map(char::to_lowercase);
    lowered.collect()
}

// The character of `text` where `needle` first matches, ignoring case. Lowercasing can lengthen a character, so each
// byte of the lowered text remembers the character it came from.
fn match_start(text: &str, needle: &str) -> Option<usize> {
    let needle_lower = lowercase(needle);
    let mut lowered = String::new();
    let mut origins = Vec::new();
    let characters = text.chars().enumerate();
    for (index, character) in characters {
        let lowers = character.to_lowercase();
        for lower in lowers {
            lowered.push(lower);
            let end = origins.len() + lower.len_utf8();
            origins.resize(end, index);
        }
    }
    let byte = lowered.find(&needle_lower)?;
    let origin = origins.get(byte)?;
    Some(*origin)
}

fn is_key_neighbour(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn is_key_character(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte.is_ascii_digit()
}

fn is_name_character(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'.'
}

fn ticket_key_at(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    if !bytes[start].is_ascii_uppercase() {
        return None;
    }
    if start > 0 && is_key_neighbour(bytes[start - 1]) {
        return None;
    }
    let mut dash = start;
    while dash < bytes.len() && is_key_character(bytes[dash]) {
        dash += 1;
    }
    let long_enough = dash - start >= 2;
    if !long_enough || bytes.get(dash) != Some(&b'-') {
        return None;
    }
    let digits_start = dash + 1;
    let mut end = digits_start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == digits_start {
        return None;
    }
    let followed = bytes.get(end).is_some_and(|byte| is_key_neighbour(*byte));
    if followed {
        return None;
    }
    Some((dash, end))
}

fn ticket_keys(text: &str) -> Vec<(usize, String)> {
    let bytes = text.as_bytes();
    let mut keys = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let Some((dash, end)) = ticket_key_at(bytes, index) else {
            index += 1;
            continue;
        };
        let letters = &text[index..dash];
        if !NOT_TICKETS.contains(&letters) {
            let key = text[index..end].to_string();
            keys.push((index, key));
        }
        index = end;
    }
    keys
}

fn pull_request_links(text: &str) -> Vec<(usize, String)> {
    let mut links = Vec::new();
    let starts = text.match_indices(PULL_REQUEST_LINK);
    for (position, prefix) in starts {
        let after = position + prefix.len();
        let rest = &text[after..];
        if let Some(topic) = pull_request_topic(rest) {
            links.push((position, topic));
        }
    }
    links
}

fn pull_request_topic(rest: &str) -> Option<String> {
    let (owner, rest) = name_and_rest(rest)?;
    let rest = rest.strip_prefix('/')?;
    let (repo, rest) = name_and_rest(rest)?;
    let rest = rest.strip_prefix("/pull/")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit);
    let length = digits.count();
    if length == 0 {
        return None;
    }
    let number = &rest[..length];
    Some(format!("{owner}/{repo}#{number}"))
}

fn name_and_rest(text: &str) -> Option<(&str, &str)> {
    let name = text.bytes().take_while(|byte| is_name_character(*byte));
    let length = name.count();
    if length == 0 {
        return None;
    }
    Some(text.split_at(length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(at_ms: u64, text: &str) -> Written {
        Written {
            at_ms: Some(at_ms),
            from: LineFrom::Note,
            text: text.into(),
        }
    }

    #[test]
    fn a_text_every_session_wrote_answers_with_the_newest_twenty_and_counts_the_rest() {
        let mut read = Vec::new();
        for index in 0..25u64 {
            let found = FoundSession {
                harness: taco_protocol::HarnessId("claude".into()),
                session_id: index.to_string(),
                state: taco_protocol::SessionState::Stopped,
                now: None,
                cwd: None,
                place: None,
                reach: None,
                lines: Vec::new(),
                more_lines: 0,
            };
            let written = vec![note(index, "deploy")];
            read.push(ReadSession { found, written });
        }

        let found = search(read, "deploy");
        let ids: Vec<&str> = found
            .sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect();
        assert_eq!(ids.len(), MAX_SESSIONS);
        assert_eq!((ids[0], ids[MAX_SESSIONS - 1]), ("24", "5"));
        assert_eq!(found.more, 5);
    }

    #[test]
    fn matching_ignores_case_puts_untimed_lines_first_and_counts_what_it_leaves_out() {
        let mut written = Vec::new();
        for at_ms in 1..=5 {
            written.push(note(at_ms, &format!("ctrl-113 step {at_ms}")));
        }
        written.push(Written {
            at_ms: None,
            from: LineFrom::Now,
            text: "On CTRL-113".into(),
        });
        written.push(Written {
            at_ms: Some(9),
            from: LineFrom::Prompt,
            text: "Something else".into(),
        });

        let (lines, more) = matching_lines(&written, "Ctrl-113");
        let read: Vec<(Option<u64>, LineFrom)> =
            lines.iter().map(|line| (line.at_ms, line.from)).collect();
        assert_eq!(
            read,
            [
                (None, LineFrom::Now),
                (Some(5), LineFrom::Note),
                (Some(4), LineFrom::Note)
            ]
        );
        assert_eq!(more, 3);
    }

    #[test]
    fn a_long_line_is_cut_around_its_match_without_splitting_a_character() {
        let padding = "é".repeat(400);
        let long = format!("{padding}needle{padding}");
        let cut = cut_around(&long, "NEEDLE");
        assert!(cut.contains("needle"), "{cut}");
        assert!(cut.chars().count() <= MAX_LINE_CHARACTERS + 2);
        assert!(cut.starts_with('…') && cut.ends_with('…'), "{cut}");

        // "İ" lowercases to two characters, so the match sits later in the lowered text than in the text itself
        let dotted = "İ".repeat(300);
        let after_dotted = format!("{dotted}needle");
        let dotted_cut = cut_around(&after_dotted, "needle");
        assert!(dotted_cut.ends_with("needle"), "{dotted_cut}");
        assert_eq!(dotted_cut.chars().count(), MAX_LINE_CHARACTERS + 1);

        let linked = format!("{padding} https://github.com/o/r/pull/7");
        let link = written_form("o/r#7");
        let linked_cut = cut_around(&linked, &link);
        assert!(linked_cut.ends_with("o/r/pull/7"), "{linked_cut}");

        assert_eq!(cut_around("short line", "line"), "short line");
    }

    #[test]
    fn topics_are_ticket_keys_and_pull_request_links_and_not_lookalikes() {
        let text = "CTRL-113 and INFRENG-1006, see https://github.com/getsentry/ops/pull/26184, in UTF-8 with SHA-256, issue #12, XCTRL-1x, A-1, CTRL-113 again";
        assert_eq!(
            topics_in(text),
            ["CTRL-113", "INFRENG-1006", "getsentry/ops#26184"]
        );
    }
}
