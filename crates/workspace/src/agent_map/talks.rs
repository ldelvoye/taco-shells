//! One message reaches the app as two halves, in either order: the sender's terminal reports sending it, and the
//! receiver's terminal reports receiving it. A session is identified by its process id, which its address holds and
//! every hook from its terminal carries. The first half of a message adds its entry to a talk; the second half finds
//! that entry and pairs with it.
//! A send to a name not learned yet waits on an outside talk until its receipt places it. An outside talk joins a
//! terminal once its process id is seen there. A half that waits too long is forgotten.

use std::collections::{BTreeMap, BTreeSet};

use taco_agents::CUT_MARK;
use taco_protocol::{MapMessage, MapPeer, MapTalk, Peer, TerminalId};

use super::{Change, shaped_if};

// A talk keeps this many of its newest messages.
const KEPT_MESSAGES: usize = 50;
// A half on a talk between two terminals waits this long for its other half.
const PAIR_WINDOW_MS: u64 = 7_200_000;
// A half on an outside talk, and a process id an outside talk remembers, wait this long to be placed.
const UNPLACED_WINDOW_MS: u64 = 600_000;
// Two messages are the same when this many characters of each agree.
const MATCH_PREFIX_CHARACTERS: usize = 200;
// A message's text in the map is cut to this many characters.
const MAX_MESSAGE_CHARACTERS: usize = 300;
// The outside agents whose address and name are both kept, at most.
const KEPT_OUTSIDE_NAMES: usize = 200;
// A terminal keeps this many talks with outside agents, the one quiet longest going first.
const KEPT_OUTSIDE_TALKS: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Half {
    Send,
    Receipt,
}

pub(super) struct Moment {
    pub(super) tick: u64,
    pub(super) now_ms: u64,
}

/// A half of a message just read: the key its text is matched by, its text and summary, when it arrived, and the terminal that reported it.
struct Arrival<'a> {
    key: String,
    text: &'a str,
    summary: Option<&'a str>,
    at_ms: u64,
    tick: u64,
    reporter: &'a TerminalId,
}

/// A talk, and whether its `terminal` sent the message in hand; between two terminals, `terminal` is the smaller id.
struct Place {
    terminal: TerminalId,
    peer: MapPeer,
    from_terminal: bool,
}

/// An entry one half of a message added, with where it sits and whether it was sent to a name, waiting for its other half.
struct Waiting {
    terminal: TerminalId,
    peer: MapPeer,
    entry: MapMessage,
    added_by: Half,
    key: String,
    by_name: bool,
}

/// An outside talk, and the process id that joins it to a terminal once a terminal is seen with it.
struct Remembered {
    terminal: TerminalId,
    label: String,
    peer: Peer,
    pid: u32,
    at_ms: u64,
}

/// Every talk on the map, and what places and pairs the next half of a message.
#[derive(Default)]
pub(super) struct Talks {
    /// The talks as the map shows them.
    shown: Vec<MapTalk>,
    /// The terminal each learned address and name belongs to.
    labels: BTreeMap<String, TerminalId>,
    /// Outside agents' addresses with their names, oldest first.
    outside_names: Vec<(String, String)>,
    /// The terminal whose latest hook carried each process id.
    pids: BTreeMap<u32, TerminalId>,
    /// The entries waiting for their other half.
    waiting: Vec<Waiting>,
    /// The outside talks waiting for their process id to be seen.
    remembered: Vec<Remembered>,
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

fn stamp(message: &mut MapMessage, talk_terminal: &TerminalId, arrival: &Arrival) {
    if *talk_terminal == *arrival.reporter {
        message.terminal_tick = Some(arrival.tick);
    } else {
        message.peer_tick = Some(arrival.tick);
    }
}

fn new_message(place: &Place, arrival: &Arrival) -> MapMessage {
    let text = cut_text(arrival.text);
    let summary = arrival.summary.map(str::to_string);
    let mut message = MapMessage {
        at_ms: arrival.at_ms,
        from_terminal: place.from_terminal,
        text,
        summary,
        terminal_tick: None,
        peer_tick: None,
    };
    stamp(&mut message, &place.terminal, arrival);
    message
}

fn reoriented(message: &mut MapMessage, owner_is_first: bool) {
    message.from_terminal = sent_by_first(message.from_terminal, owner_is_first);
    if !owner_is_first {
        std::mem::swap(&mut message.terminal_tick, &mut message.peer_tick);
    }
}

// The address when there is one, else the name: a name can be reused, an address cannot.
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

fn newest_at(talk: &MapTalk) -> Option<u64> {
    let newest = talk.messages.last()?;
    Some(newest.at_ms)
}

fn mentions(talk_terminal: &TerminalId, talk_peer: &MapPeer, terminal: &TerminalId) -> bool {
    *talk_terminal == *terminal || *talk_peer == MapPeer::Terminal(terminal.clone())
}

fn sent_by_first(sent_by_owner: bool, owner_is_first: bool) -> bool {
    sent_by_owner == owner_is_first
}

fn between(sender: &TerminalId, receiver: &TerminalId) -> Place {
    let (first, second) = ordered(sender, receiver);
    let from_terminal = *sender == first;
    Place {
        terminal: first,
        peer: MapPeer::Terminal(second),
        from_terminal,
    }
}

fn outside(terminal: &TerminalId, label: &str, from_terminal: bool) -> Place {
    Place {
        terminal: terminal.clone(),
        peer: MapPeer::Outside(label.to_string()),
        from_terminal,
    }
}

impl Waiting {
    fn is_on(&self, terminal: &TerminalId, peer: &MapPeer) -> bool {
        self.terminal == *terminal && self.peer == *peer
    }

    fn is_recent(&self, now_ms: u64) -> bool {
        let age = now_ms.saturating_sub(self.entry.at_ms);
        match self.peer {
            MapPeer::Terminal(_) => age < PAIR_WINDOW_MS,
            MapPeer::Outside(_) => age < UNPLACED_WINDOW_MS,
        }
    }

    fn pairs_with(&self, place: &Place, added_by: Half, key: &str) -> bool {
        let same_direction = self.entry.from_terminal == place.from_terminal;
        let on_place = self.is_on(&place.terminal, &place.peer);
        self.added_by == added_by && on_place && same_direction && self.key == key
    }

    fn is_unplaced_by_name(&self, sender: &TerminalId, key: &str) -> bool {
        let to_outside = matches!(self.peer, MapPeer::Outside(_));
        let from_sender = self.terminal == *sender && self.added_by == Half::Send;
        self.by_name && from_sender && to_outside && self.key == key
    }

    fn is_receipt_from(&self, sender: &TerminalId, key: &str) -> bool {
        let MapPeer::Terminal(peer) = &self.peer else {
            return false;
        };
        let sent_by_terminal = self.terminal == *sender && self.entry.from_terminal;
        let sent_by_peer = *peer == *sender && !self.entry.from_terminal;
        let from_sender = sent_by_terminal || sent_by_peer;
        self.added_by == Half::Receipt && from_sender && self.key == key
    }
}

impl Remembered {
    fn is_recent(&self, now_ms: u64) -> bool {
        let age = now_ms.saturating_sub(self.at_ms);
        age < UNPLACED_WINDOW_MS
    }

    fn is_for(&self, terminal: &TerminalId, label: &str) -> bool {
        self.terminal == *terminal && self.label == label
    }
}

impl Talks {
    pub(super) fn from_saved(talks: Vec<MapTalk>) -> Talks {
        Talks {
            shown: talks,
            ..Talks::default()
        }
    }

    pub(super) fn stored(&self) -> Vec<MapTalk> {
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

    /// Makes a terminal's process ids exactly its latest post's; shaped when that joined an outside talk to it.
    pub(super) fn seen(&mut self, terminal: &TerminalId, pids: &[u32], now_ms: u64) -> Change {
        self.expire(now_ms);
        self.pids.retain(|_, known| known != terminal);
        let mut joined = false;
        for pid in pids {
            self.pids.insert(*pid, terminal.clone());
            if self.join_remembered(*pid, terminal) {
                joined = true;
            }
        }
        shaped_if(joined)
    }

    pub(super) fn message_out(
        &mut self,
        sender: &TerminalId,
        to: &Peer,
        receiver_pid: Option<u32>,
        text: &str,
        summary: Option<&str>,
        moment: Moment,
    ) -> Change {
        self.expire(moment.now_ms);
        let key = match_key(text);
        let arrival = Arrival {
            key,
            text,
            summary,
            at_ms: moment.now_ms,
            tick: moment.tick,
            reporter: sender,
        };
        let Some(receiver) = self.receiver_of(to, receiver_pid) else {
            return self.send_unplaced(sender, to, receiver_pid, &arrival);
        };
        if receiver == *sender {
            return Change::None;
        }
        self.send_between(sender, &receiver, &arrival)
    }

    pub(super) fn message_in(
        &mut self,
        receiver: &TerminalId,
        from: &Peer,
        sender_pid: Option<u32>,
        text: &str,
        moment: Moment,
    ) -> Change {
        self.expire(moment.now_ms);
        let key = match_key(text);
        let arrival = Arrival {
            key,
            text,
            summary: None,
            at_ms: moment.now_ms,
            tick: moment.tick,
            reporter: receiver,
        };
        let Some(sender) = self.terminal_of(sender_pid) else {
            return self.receive_from_outside(receiver, from, sender_pid, &arrival);
        };
        if sender == *receiver {
            return Change::None;
        }
        let learned = self.learn(from, &sender);
        let received = self.receive_between(&sender, receiver, &arrival);
        learned.max(received)
    }

    pub(super) fn forget(&mut self, terminal: &TerminalId) -> bool {
        let before = self.shown.len();
        self.shown
            .retain(|talk| !mentions(&talk.terminal, &talk.peer, terminal));
        let removed = self.shown.len() != before;
        self.labels.retain(|_, known| known != terminal);
        self.pids.retain(|_, known| known != terminal);
        self.waiting
            .retain(|waiting| !mentions(&waiting.terminal, &waiting.peer, terminal));
        self.remembered
            .retain(|remembered| remembered.terminal != *terminal);
        removed
    }

    fn expire(&mut self, now_ms: u64) {
        self.waiting.retain(|waiting| waiting.is_recent(now_ms));
        self.remembered
            .retain(|remembered| remembered.is_recent(now_ms));
    }

    fn outside_name(&self, label: &str) -> String {
        let found = self
            .outside_names
            .iter()
            .find(|(address, _)| address == label);
        if let Some((_, name)) = found {
            return name.clone();
        }
        label.to_string()
    }

    fn terminal_of(&self, pid: Option<u32>) -> Option<TerminalId> {
        let pid = pid?;
        let terminal = self.pids.get(&pid)?;
        Some(terminal.clone())
    }

    fn receiver_of(&self, to: &Peer, receiver_pid: Option<u32>) -> Option<TerminalId> {
        if let Some(terminal) = self.terminal_of(receiver_pid) {
            return Some(terminal);
        }
        let label = label_of(to)?;
        if let Some(terminal) = self.labels.get(&label) {
            return Some(terminal.clone());
        }
        let filed = self.outside_name(&label);
        let terminal = self.labels.get(&filed)?;
        Some(terminal.clone())
    }

    fn learn(&mut self, peer: &Peer, terminal: &TerminalId) -> Change {
        let given = [peer.address.clone(), peer.name.clone()];
        let mut joined = false;
        for label in given.into_iter().flatten() {
            self.labels.insert(label.clone(), terminal.clone());
            if self.join_every_outside(&label, terminal) {
                joined = true;
            }
        }
        shaped_if(joined)
    }

    fn send_between(
        &mut self,
        sender: &TerminalId,
        receiver: &TerminalId,
        arrival: &Arrival,
    ) -> Change {
        let place = between(sender, receiver);
        let oldest_receipt = self
            .waiting
            .iter()
            .position(|waiting| waiting.pairs_with(&place, Half::Receipt, &arrival.key));
        let Some(index) = oldest_receipt else {
            self.add_entry(place, arrival, Half::Send, false);
            return Change::Shaped;
        };
        let paired = self.waiting.remove(index);
        self.complete_with_send(&paired, arrival)
    }

    fn send_unplaced(
        &mut self,
        sender: &TerminalId,
        to: &Peer,
        receiver_pid: Option<u32>,
        arrival: &Arrival,
    ) -> Change {
        if let Some(address) = &to.address {
            let filed = self.outside_name(address);
            if let Some(pid) = receiver_pid {
                self.remember(sender, &filed, to, pid, arrival.at_ms);
            }
            let place = outside(sender, &filed, true);
            self.add_entry(place, arrival, Half::Send, false);
            return Change::Shaped;
        }
        let Some(name) = &to.name else {
            return Change::None;
        };
        let oldest_receipt = self
            .waiting
            .iter()
            .position(|waiting| waiting.is_receipt_from(sender, &arrival.key));
        if let Some(index) = oldest_receipt {
            let paired = self.waiting.remove(index);
            return self.complete_with_send(&paired, arrival);
        }
        let place = outside(sender, name, true);
        self.add_entry(place, arrival, Half::Send, true);
        Change::Shaped
    }

    fn receive_between(
        &mut self,
        sender: &TerminalId,
        receiver: &TerminalId,
        arrival: &Arrival,
    ) -> Change {
        let place = between(sender, receiver);
        let oldest_send = self
            .waiting
            .iter()
            .position(|waiting| waiting.pairs_with(&place, Half::Send, &arrival.key));
        if let Some(index) = oldest_send {
            let paired = self.waiting.remove(index);
            return self.stamp_paired(&paired, arrival);
        }
        let sent_to_a_name = self
            .waiting
            .iter()
            .position(|waiting| waiting.is_unplaced_by_name(sender, &arrival.key));
        if let Some(index) = sent_to_a_name {
            let claimed = self.waiting.remove(index);
            self.move_between(&claimed, receiver, arrival);
            return Change::Shaped;
        }
        self.add_entry(place, arrival, Half::Receipt, false);
        Change::Shaped
    }

    fn receive_from_outside(
        &mut self,
        receiver: &TerminalId,
        from: &Peer,
        sender_pid: Option<u32>,
        arrival: &Arrival,
    ) -> Change {
        let Some(label) = outside_label_of(from) else {
            return Change::None;
        };
        if let Some(name) = &from.name
            && let Some(address) = &from.address
        {
            self.name_outside(address, name);
        }
        let filed = self.outside_name(&label);
        if let Some(pid) = sender_pid {
            self.remember(receiver, &filed, from, pid, arrival.at_ms);
        }
        let place = outside(receiver, &filed, false);
        self.add_entry(place, arrival, Half::Receipt, false);
        Change::Shaped
    }

    fn complete_with_send(&mut self, paired: &Waiting, arrival: &Arrival) -> Change {
        let Some(index) = self.talk_index(&paired.terminal, &paired.peer) else {
            return Change::None;
        };
        let talk = &mut self.shown[index];
        let found = talk
            .messages
            .iter_mut()
            .find(|message| **message == paired.entry);
        let Some(entry) = found else {
            return Change::None;
        };
        let before = entry.clone();
        entry.text = cut_text(arrival.text);
        entry.summary = arrival.summary.map(str::to_string);
        entry.at_ms = entry.at_ms.min(arrival.at_ms);
        stamp(entry, &paired.terminal, arrival);
        let changed = *entry != before;
        talk.messages.sort_by_key(|message| message.at_ms);
        shaped_if(changed)
    }

    fn stamp_paired(&mut self, paired: &Waiting, arrival: &Arrival) -> Change {
        let Some(index) = self.talk_index(&paired.terminal, &paired.peer) else {
            return Change::None;
        };
        let messages = &mut self.shown[index].messages;
        let found = messages
            .iter_mut()
            .find(|message| **message == paired.entry);
        let Some(entry) = found else {
            return Change::None;
        };
        stamp(entry, &paired.terminal, arrival);
        Change::Shaped
    }

    fn move_between(&mut self, claimed: &Waiting, receiver: &TerminalId, arrival: &Arrival) {
        let Some(mut message) = self.take_entry(claimed) else {
            return;
        };
        let place = between(&claimed.terminal, receiver);
        reoriented(&mut message, place.from_terminal);
        stamp(&mut message, &place.terminal, arrival);
        self.push_sorted(place.terminal, place.peer, vec![message]);
    }

    fn name_outside(&mut self, address: &str, name: &str) {
        self.outside_names.retain(|(known, _)| known != address);
        self.outside_names
            .push((address.to_string(), name.to_string()));
        let excess = self.outside_names.len().saturating_sub(KEPT_OUTSIDE_NAMES);
        self.outside_names.drain(..excess);
        let by_address = MapPeer::Outside(address.to_string());
        let owners: Vec<TerminalId> = self
            .shown
            .iter()
            .filter(|talk| talk.peer == by_address)
            .map(|talk| talk.terminal.clone())
            .collect();
        for owner in owners {
            self.rename_outside(&owner, address, name);
        }
    }

    fn rename_outside(&mut self, owner: &TerminalId, old_label: &str, new_label: &str) {
        let old_peer = MapPeer::Outside(old_label.to_string());
        let new_peer = MapPeer::Outside(new_label.to_string());
        let Some(index) = self.talk_index(owner, &old_peer) else {
            return;
        };
        let moved = self.shown.remove(index);
        for waiting in &mut self.waiting {
            if waiting.is_on(owner, &old_peer) {
                waiting.peer = new_peer.clone();
            }
        }
        for remembered in &mut self.remembered {
            if remembered.is_for(owner, old_label) {
                remembered.label = new_label.to_string();
            }
        }
        self.push_sorted(owner.clone(), new_peer, moved.messages);
    }

    fn join_remembered(&mut self, pid: u32, terminal: &TerminalId) -> bool {
        let all = std::mem::take(&mut self.remembered);
        let (found, kept): (Vec<Remembered>, Vec<Remembered>) = all
            .into_iter()
            .partition(|remembered| remembered.pid == pid);
        self.remembered = kept;
        let mut joined = false;
        for remembered in found {
            if remembered.terminal == *terminal {
                continue;
            }
            let learned = self.learn(&remembered.peer, terminal);
            let placed = self.join_outside(&remembered.terminal, &remembered.label, terminal);
            if learned == Change::Shaped || placed {
                joined = true;
            }
        }
        joined
    }

    fn join_every_outside(&mut self, label: &str, terminal: &TerminalId) -> bool {
        let peer = MapPeer::Outside(label.to_string());
        let owners: Vec<TerminalId> = self
            .shown
            .iter()
            .filter(|talk| talk.peer == peer && talk.terminal != *terminal)
            .map(|talk| talk.terminal.clone())
            .collect();
        let mut joined = false;
        for owner in owners {
            if self.join_outside(&owner, label, terminal) {
                joined = true;
            }
        }
        joined
    }

    fn join_outside(&mut self, owner: &TerminalId, label: &str, other: &TerminalId) -> bool {
        let peer = MapPeer::Outside(label.to_string());
        let Some(index) = self.talk_index(owner, &peer) else {
            return false;
        };
        let moved = self.shown.remove(index);
        let place = between(owner, other);
        let mut messages = moved.messages;
        for message in &mut messages {
            reoriented(message, place.from_terminal);
        }
        for waiting in &mut self.waiting {
            if !waiting.is_on(owner, &peer) {
                continue;
            }
            waiting.terminal = place.terminal.clone();
            waiting.peer = place.peer.clone();
            reoriented(&mut waiting.entry, place.from_terminal);
        }
        self.remembered
            .retain(|remembered| !remembered.is_for(owner, label));
        self.push_sorted(place.terminal, place.peer, messages);
        true
    }

    fn remember(&mut self, terminal: &TerminalId, label: &str, peer: &Peer, pid: u32, at_ms: u64) {
        let known = self
            .remembered
            .iter_mut()
            .find(|remembered| remembered.pid == pid && remembered.is_for(terminal, label));
        if let Some(remembered) = known {
            remembered.at_ms = at_ms;
            return;
        }
        self.remembered.push(Remembered {
            terminal: terminal.clone(),
            label: label.to_string(),
            peer: peer.clone(),
            pid,
            at_ms,
        });
    }

    fn add_entry(&mut self, place: Place, arrival: &Arrival, added_by: Half, by_name: bool) {
        let entry = new_message(&place, arrival);
        let talk = self.talk_mut(place.terminal.clone(), place.peer.clone());
        talk.messages.push(entry.clone());
        trim(talk);
        let key = arrival.key.clone();
        let is_outside = matches!(place.peer, MapPeer::Outside(_));
        let terminal = place.terminal.clone();
        self.waiting.push(Waiting {
            terminal: place.terminal,
            peer: place.peer,
            entry,
            added_by,
            key,
            by_name,
        });
        if is_outside {
            self.cap_outside(&terminal);
        }
    }

    fn cap_outside(&mut self, terminal: &TerminalId) {
        let outside_talks: Vec<(usize, Option<u64>)> = self
            .shown
            .iter()
            .enumerate()
            .filter(|(_, talk)| talk.terminal == *terminal)
            .filter(|(_, talk)| matches!(talk.peer, MapPeer::Outside(_)))
            .map(|(index, talk)| (index, newest_at(talk)))
            .collect();
        if outside_talks.len() <= KEPT_OUTSIDE_TALKS {
            return;
        }
        let quietest = outside_talks.iter().min_by_key(|(_, newest)| *newest);
        let Some((index, _)) = quietest else {
            return;
        };
        let dropped = self.shown.remove(*index);
        self.waiting
            .retain(|waiting| !waiting.is_on(&dropped.terminal, &dropped.peer));
        let MapPeer::Outside(label) = &dropped.peer else {
            return;
        };
        self.remembered
            .retain(|remembered| !remembered.is_for(&dropped.terminal, label));
    }

    fn take_entry(&mut self, waiting: &Waiting) -> Option<MapMessage> {
        let index = self.talk_index(&waiting.terminal, &waiting.peer)?;
        let messages = &mut self.shown[index].messages;
        let position = messages
            .iter()
            .position(|message| *message == waiting.entry)?;
        let message = messages.remove(position);
        let emptied = messages.is_empty();
        if emptied {
            self.shown.remove(index);
        }
        Some(message)
    }

    fn push_sorted(&mut self, terminal: TerminalId, peer: MapPeer, messages: Vec<MapMessage>) {
        let talk = self.talk_mut(terminal, peer);
        talk.messages.extend(messages);
        talk.messages.sort_by_key(|message| message.at_ms);
        trim(talk);
    }

    fn talk_index(&self, terminal: &TerminalId, peer: &MapPeer) -> Option<usize> {
        self.shown
            .iter()
            .position(|talk| talk.terminal == *terminal && talk.peer == *peer)
    }

    fn talk_mut(&mut self, terminal: TerminalId, peer: MapPeer) -> &mut MapTalk {
        if let Some(index) = self.talk_index(&terminal, &peer) {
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
