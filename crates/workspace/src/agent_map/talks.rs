use std::collections::{BTreeMap, BTreeSet};

use taco_agents::CUT_MARK;
use taco_protocol::{MapMessage, MapPeer, MapTalk, Peer, TerminalId};

use super::Change;

// A talk keeps this many of its newest messages.
const KEPT_MESSAGES: usize = 50;
// A sent message waits this long for a terminal to receive the same text.
const MATCH_WINDOW_MS: u64 = 600_000;
// Two messages are the same when this many characters of each agree.
const MATCH_PREFIX_CHARACTERS: usize = 200;
// A message's text in the map is cut to this many characters.
const MAX_MESSAGE_CHARACTERS: usize = 300;

/// A sent message whose receiver is not known yet; the receiver's copy is recognised by its text.
struct Unmatched {
    sender: TerminalId,
    to: String,
    key: String,
    at_ms: u64,
}

/// A sent message already on its talk, kept so that its receipt is not added a second time.
struct Placed {
    sender: TerminalId,
    receiver: TerminalId,
    key: String,
    at_ms: u64,
}

#[derive(Default)]
pub(super) struct Talks {
    shown: Vec<MapTalk>,
    labels: BTreeMap<String, TerminalId>,
    outside_names: BTreeMap<String, String>,
    unmatched: Vec<Unmatched>,
    placed: Vec<Placed>,
}

fn ordered(first: &TerminalId, second: &TerminalId) -> (TerminalId, TerminalId) {
    if first <= second {
        return (first.clone(), second.clone());
    }
    (second.clone(), first.clone())
}

fn trim(talk: &mut MapTalk) {
    let excess = talk.messages.len().saturating_sub(KEPT_MESSAGES);
    talk.messages.drain(..excess);
}

fn match_key(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let collapsed = words.join(" ");
    collapsed.chars().take(MATCH_PREFIX_CHARACTERS).collect()
}

fn cut_text(text: &str) -> String {
    let length = text.chars().count();
    if length <= MAX_MESSAGE_CHARACTERS {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX_MESSAGE_CHARACTERS).collect();
    format!("{kept}{CUT_MARK}")
}

// A terminal's peer is looked up by its address first: a name can be reused, an address cannot.
fn label_of(peer: &Peer) -> Option<String> {
    if let Some(address) = &peer.address {
        return Some(address.clone());
    }
    peer.name.clone()
}

// An outside agent is shown by its name, which is what the user knows it by.
fn outside_label_of(peer: &Peer) -> Option<String> {
    if let Some(name) = &peer.name {
        return Some(name.clone());
    }
    peer.address.clone()
}

fn is_recent(at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(at_ms) < MATCH_WINDOW_MS
}

fn mentions(talk: &MapTalk, terminal: &TerminalId) -> bool {
    talk.terminal == *terminal || talk.peer == MapPeer::Terminal(terminal.clone())
}

impl Talks {
    pub(super) fn from_saved(talks: Vec<MapTalk>) -> Talks {
        Talks {
            shown: talks,
            ..Talks::default()
        }
    }

    pub(super) fn shown(&self) -> Vec<MapTalk> {
        self.shown.clone()
    }

    pub(super) fn terminals(&self) -> BTreeSet<TerminalId> {
        let mut terminals = BTreeSet::new();
        for talk in &self.shown {
            terminals.insert(talk.terminal.clone());
            if let MapPeer::Terminal(peer) = &talk.peer {
                terminals.insert(peer.clone());
            }
        }
        terminals
    }

    pub(super) fn message_out(
        &mut self,
        sender: &TerminalId,
        to: &Peer,
        text: &str,
        now_ms: u64,
    ) -> Change {
        self.expire(now_ms);
        let Some(label) = label_of(to) else {
            return Change::None;
        };
        let key = match_key(text);
        let known = self.labels.get(&label).cloned();
        let Some(receiver) = known else {
            let filed = self.outside_name(&label);
            self.add_outside(sender, &filed, true, text, now_ms);
            let sender = sender.clone();
            self.unmatched.push(Unmatched {
                sender,
                to: filed,
                key,
                at_ms: now_ms,
            });
            return Change::Shaped;
        };
        if receiver == *sender {
            return Change::None;
        }
        self.add_between(sender, &receiver, text, now_ms);
        let sender = sender.clone();
        self.placed.push(Placed {
            sender,
            receiver,
            key,
            at_ms: now_ms,
        });
        Change::Shaped
    }

    pub(super) fn message_in(
        &mut self,
        receiver: &TerminalId,
        from: &Peer,
        text: &str,
        now_ms: u64,
    ) -> Change {
        self.expire(now_ms);
        let key = match_key(text);
        if let Some(sender) = self.known_sender(from) {
            return self.receive_from_known(&sender, receiver, &key, text, now_ms);
        }
        if let Some(sent) = self.take_unmatched(receiver, &key) {
            self.join_matched(sent, from, receiver);
            return Change::Shaped;
        }
        let Some(label) = outside_label_of(from) else {
            return Change::None;
        };
        if let Some(name) = &from.name
            && let Some(address) = &from.address
        {
            self.outside_names.insert(address.clone(), name.clone());
        }
        self.add_outside(receiver, &label, false, text, now_ms);
        Change::Shaped
    }

    pub(super) fn forget(&mut self, terminal: &TerminalId) -> bool {
        let before = self.shown.len();
        self.shown.retain(|talk| !mentions(talk, terminal));
        let removed = self.shown.len() != before;
        self.labels.retain(|_, known| known != terminal);
        self.unmatched.retain(|sent| sent.sender != *terminal);
        self.placed
            .retain(|sent| sent.sender != *terminal && sent.receiver != *terminal);
        removed
    }

    fn outside_name(&self, label: &str) -> String {
        if let Some(name) = self.outside_names.get(label) {
            return name.clone();
        }
        label.to_string()
    }

    fn expire(&mut self, now_ms: u64) {
        self.unmatched.retain(|sent| is_recent(sent.at_ms, now_ms));
        self.placed.retain(|sent| is_recent(sent.at_ms, now_ms));
    }

    fn known_sender(&self, from: &Peer) -> Option<TerminalId> {
        if let Some(address) = &from.address
            && let Some(terminal) = self.labels.get(address)
        {
            return Some(terminal.clone());
        }
        if let Some(name) = &from.name
            && let Some(terminal) = self.labels.get(name)
        {
            return Some(terminal.clone());
        }
        None
    }

    fn receive_from_known(
        &mut self,
        sender: &TerminalId,
        receiver: &TerminalId,
        key: &str,
        text: &str,
        now_ms: u64,
    ) -> Change {
        if sender == receiver {
            return Change::None;
        }
        let waiting = self.placed.iter().position(|sent| {
            sent.sender == *sender && sent.receiver == *receiver && sent.key == key
        });
        if let Some(index) = waiting {
            self.placed.remove(index);
            return Change::None;
        }
        self.add_between(sender, receiver, text, now_ms);
        Change::Shaped
    }

    fn take_unmatched(&mut self, receiver: &TerminalId, key: &str) -> Option<Unmatched> {
        let newest = self
            .unmatched
            .iter()
            .rposition(|sent| sent.sender != *receiver && sent.key == key)?;
        Some(self.unmatched.remove(newest))
    }

    fn join_matched(&mut self, sent: Unmatched, from: &Peer, receiver: &TerminalId) {
        let sender = sent.sender;
        if let Some(address) = &from.address {
            self.labels.insert(address.clone(), sender.clone());
        }
        if let Some(name) = &from.name {
            self.labels.insert(name.clone(), sender.clone());
        }
        self.labels.insert(sent.to.clone(), receiver.clone());
        self.place_others_to(&sender, &sent.to, receiver);
        self.merge_outside(&sender, &sent.to, receiver);
    }

    fn place_others_to(&mut self, sender: &TerminalId, label: &str, receiver: &TerminalId) {
        let (same, rest): (Vec<Unmatched>, Vec<Unmatched>) = std::mem::take(&mut self.unmatched)
            .into_iter()
            .partition(|sent| sent.sender == *sender && sent.to == label);
        self.unmatched = rest;
        for sent in same {
            self.placed.push(Placed {
                sender: sender.clone(),
                receiver: receiver.clone(),
                key: sent.key,
                at_ms: sent.at_ms,
            });
        }
    }

    fn merge_outside(&mut self, sender: &TerminalId, label: &str, receiver: &TerminalId) {
        let peer = MapPeer::Outside(label.to_string());
        let outside = self
            .shown
            .iter()
            .position(|talk| talk.terminal == *sender && talk.peer == peer);
        let Some(index) = outside else {
            return;
        };
        let moved = self.shown.remove(index);
        let (first, second) = ordered(sender, receiver);
        let sender_is_first = *sender == first;
        let talk = self.talk_mut(first, MapPeer::Terminal(second));
        for mut message in moved.messages {
            let sent_by_first = message.from_terminal == sender_is_first;
            message.from_terminal = sent_by_first;
            talk.messages.push(message);
        }
        talk.messages.sort_by_key(|message| message.at_ms);
        trim(talk);
    }

    fn add_between(&mut self, sender: &TerminalId, other: &TerminalId, text: &str, now_ms: u64) {
        let (first, second) = ordered(sender, other);
        let from_terminal = *sender == first;
        let message = MapMessage {
            at_ms: now_ms,
            from_terminal,
            text: cut_text(text),
        };
        self.push_message(first, MapPeer::Terminal(second), message);
    }

    fn add_outside(
        &mut self,
        terminal: &TerminalId,
        label: &str,
        from_terminal: bool,
        text: &str,
        now_ms: u64,
    ) {
        let message = MapMessage {
            at_ms: now_ms,
            from_terminal,
            text: cut_text(text),
        };
        let peer = MapPeer::Outside(label.to_string());
        self.push_message(terminal.clone(), peer, message);
    }

    fn push_message(&mut self, terminal: TerminalId, peer: MapPeer, message: MapMessage) {
        let talk = self.talk_mut(terminal, peer);
        talk.messages.push(message);
        trim(talk);
    }

    fn talk_mut(&mut self, terminal: TerminalId, peer: MapPeer) -> &mut MapTalk {
        let found = self
            .shown
            .iter()
            .position(|talk| talk.terminal == terminal && talk.peer == peer);
        if let Some(index) = found {
            return &mut self.shown[index];
        }
        self.shown.push(MapTalk {
            terminal,
            peer,
            messages: Vec::new(),
        });
        let last = self.shown.len() - 1;
        &mut self.shown[last]
    }
}
