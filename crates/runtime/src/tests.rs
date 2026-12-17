use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use taco_ghostty::{Snapshot, Step, Terminal};
use taco_protocol::{
    CellSize, CursorShape, ProgramState, ProgramStatusKind, Rgb, RuntimeAnswer, RuntimeCommand,
    RuntimeQuery, RuntimeReport, TerminalColors, TerminalEvent, TerminalId, TerminalRequest,
    TerminalSize, TerminalStart,
};

use crate::core::{Core, Effect, Input};
use crate::shells::Shells;

const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };
const NO_CELL: CellSize = CellSize {
    width_px: 0,
    height_px: 0,
};
const HOME: &str = "/Users/someone";

#[derive(Default)]
struct FakeShells {
    started: Vec<(TerminalId, Option<String>)>,
    written: Vec<(TerminalId, Vec<u8>)>,
    resized: Vec<(TerminalId, TerminalSize)>,
    directories: HashMap<TerminalId, String>,
    busy: HashSet<TerminalId>,
    refuse: HashSet<TerminalId>,
    pids: HashMap<TerminalId, u32>,
}

impl Shells for FakeShells {
    fn start(
        &mut self,
        id: &TerminalId,
        directory: Option<&str>,
        _size: TerminalSize,
    ) -> Option<String> {
        let requested = directory.map(String::from);
        self.started.push((id.clone(), requested.clone()));
        if self.refuse.contains(id) {
            return None;
        }
        let used = match requested {
            Some(directory) => directory,
            None => HOME.to_string(),
        };
        self.directories.insert(id.clone(), used.clone());
        Some(used)
    }
    fn write(&mut self, id: &TerminalId, data: &[u8]) {
        self.written.push((id.clone(), data.to_vec()));
    }
    fn resize(&mut self, id: &TerminalId, size: TerminalSize) {
        self.resized.push((id.clone(), size));
    }
    fn close(&mut self, _id: &TerminalId) {}
    fn directory(&self, id: &TerminalId) -> Option<String> {
        self.directories.get(id).cloned()
    }
    fn at_prompt(&self, id: &TerminalId) -> bool {
        !self.busy.contains(id)
    }
    fn foreground_commands(&self, _id: &TerminalId) -> Vec<String> {
        Vec::new()
    }
    fn shell_pid(&self, id: &TerminalId) -> Option<u32> {
        self.pids.get(id).copied()
    }
    fn set_list_entry(&mut self, _variable: &str, _on: bool) {}
}

fn id(name: &str) -> TerminalId {
    TerminalId(name.to_string())
}

fn start(name: &str) -> TerminalStart {
    TerminalStart {
        id: id(name),
        directory: None,
        command: None,
        size: SIZE,
    }
}

fn opened(names: &[&str]) -> (Core<FakeShells>, Instant) {
    let mut core = Core::new(FakeShells::default());
    let now = Instant::now();
    for name in names {
        let open = RuntimeCommand::Open(start(name));
        core.handle(Input::Command(open), now);
    }
    (core, now)
}

fn output(core: &mut Core<FakeShells>, name: &str, data: &[u8], now: Instant) -> Vec<Effect> {
    let input = Input::Output {
        id: id(name),
        data: data.to_vec(),
    };
    core.handle(input, now)
}

#[test]
fn program_status_is_passive_and_keeps_each_report_in_order() {
    let (mut core, now) = opened(&["a"]);
    let working = b"\x1b]7501;state=working:app=example\x07";
    let off = output(&mut core, "a", working, now);
    assert!(reports(&off).is_empty());

    let enable = RuntimeCommand::ProgramStatusEnabled(true);
    core.handle(Input::Command(enable), now);
    output(&mut core, "a", b"\x1b]750", now);
    let bytes = b"1;?\x1b\\\x1b[5n\x1b]7501;state=blocked:app=example:kind=question:id=start/menu\x07\x1b]7501;state=clear:id=start/menu\x1b\\";
    let effects = output(&mut core, "a", bytes, now);
    let terminal = id("a");
    let written = &core.shells_mut().written;
    assert_eq!(written, &[(terminal.clone(), b"\x1b[0n".to_vec())]);
    let observed = reports(&effects);
    let [
        RuntimeReport::ProgramStatus {
            id: first,
            status: blocked,
        },
        RuntimeReport::ProgramStatus {
            id: second,
            status: cleared,
        },
    ] = observed.as_slice()
    else {
        panic!("expected two status reports, got {observed:?}");
    };
    assert_eq!(first, &terminal);
    assert_eq!(second, &terminal);
    assert_eq!(blocked.app, "example");
    assert_eq!(blocked.record_id, "start/menu");
    assert_eq!(blocked.state, ProgramState::Blocked);
    assert_eq!(blocked.kind, Some(ProgramStatusKind::Question));
    assert_eq!(cleared.state, ProgramState::Clear);
    assert_eq!(cleared.record_id, "start/menu");
    assert!(cleared.app.is_empty());

    let mut burst = String::new();
    for index in 0..65 {
        let record = format!("\x1b]7501;state=working:app=example:id={index}\x07");
        burst.push_str(&record);
    }
    burst.push_str("\x1b]7501;state=done:app=example\x07");
    let repeated_idle = "\x1b]7501;state=idle:app=example\x07".repeat(80);
    burst.push_str(&repeated_idle);
    let data = burst.as_bytes();
    let effects = output(&mut core, "a", data, now);
    let kept = reports(&effects);
    assert_eq!(kept.len(), 64);
    let RuntimeReport::ProgramStatus { status, .. } = kept[0] else {
        panic!("missing oldest retained report");
    };
    assert_eq!(status.record_id, "3");
    let [
        RuntimeReport::ProgramStatus { status: done, .. },
        RuntimeReport::ProgramStatus { status: idle, .. },
    ] = &kept[62..]
    else {
        panic!("missing completion");
    };
    assert_eq!(done.state, ProgramState::Done);
    assert_eq!(idle.state, ProgramState::Idle);

    let start_b = start("b");
    let open = RuntimeCommand::Open(start_b);
    core.handle(Input::Command(open), now);
    let second = id("b");
    core.shells_mut().busy.insert(second);
    output(&mut core, "b", b"program starts", now);
    let active = output(&mut core, "b", working, now);
    let new_reports = reports(&active);
    assert!(
        matches!(new_reports.as_slice(), [RuntimeReport::ProgramStatus { id, .. }] if id.0 == "b")
    );
    let repeated = output(&mut core, "b", working, now);
    assert!(reports(&repeated).is_empty());
    let disable = RuntimeCommand::ProgramStatusEnabled(false);
    let disabled = core.handle(Input::Command(disable), now);
    let clears = reports(&disabled);
    for name in ["a", "b"] {
        assert!(clears.iter().any(|report| matches!(
            report,
            RuntimeReport::ProgramStatus { id, status }
                if id.0 == name && status.state == ProgramState::Clear && status.record_id.is_empty()
        )));
    }
    let after = output(&mut core, "b", working, now);
    assert!(reports(&after).is_empty());
    let enable = RuntimeCommand::ProgramStatusEnabled(true);
    core.handle(Input::Command(enable), now);
    let restarted = output(&mut core, "b", working, now);
    assert_eq!(reports(&restarted).len(), 1);
}

fn request(core: &mut Core<FakeShells>, request: TerminalRequest, now: Instant) -> Vec<Effect> {
    core.handle(Input::Request(request), now)
}

fn events(effects: &[Effect]) -> Vec<&TerminalEvent> {
    let mut events = Vec::new();
    for effect in effects {
        if let Effect::Event(event) = effect {
            events.push(event);
        }
    }
    events
}

fn reports(effects: &[Effect]) -> Vec<&RuntimeReport> {
    let mut reports = Vec::new();
    for effect in effects {
        if let Effect::Report(report) = effect {
            reports.push(report);
        }
    }
    reports
}

/// What a view would end up with after applying these events in order.
fn apply(events: &[&TerminalEvent], view: &mut Option<Terminal>) {
    for event in events {
        match event {
            TerminalEvent::Attached { screen, .. } => {
                *view = Some(Terminal::restore(screen).unwrap())
            }
            TerminalEvent::History { part, last, .. } => {
                let terminal = view.as_mut().unwrap();
                terminal.push_history(part, *last);
                while terminal.step_history().unwrap() == Step::Applied {}
            }
            TerminalEvent::Output { data, .. } => view.as_mut().unwrap().write(data),
            TerminalEvent::Resized { size, .. } => {
                view.as_mut().unwrap().resize(*size, 0, 0).unwrap()
            }
            TerminalEvent::Cleared { .. } => view.as_mut().unwrap().clear().unwrap(),
            TerminalEvent::CursorDefaults { shape, blink, .. } => {
                let terminal = view.as_mut().unwrap();
                terminal.set_cursor_defaults(*shape, *blink).unwrap();
            }
            TerminalEvent::End { .. } => {}
        }
    }
}

fn encoded(terminal: &Terminal) -> Vec<u8> {
    let snapshot = Snapshot::take(terminal).unwrap();
    let mut bytes = snapshot.screen().to_vec();
    for part in snapshot.history() {
        bytes.extend_from_slice(part);
    }
    bytes
}

fn kind(event: &TerminalEvent) -> &'static str {
    match event {
        TerminalEvent::Attached { .. } => "attached",
        TerminalEvent::History { .. } => "history",
        TerminalEvent::Output { .. } => "output",
        TerminalEvent::Resized { .. } => "resized",
        TerminalEvent::Cleared { .. } => "cleared",
        TerminalEvent::CursorDefaults { .. } => "cursor defaults",
        TerminalEvent::End { .. } => "end",
    }
}

#[test]
fn a_view_gets_the_output_before_its_attach_in_the_snapshot_and_follows_in_order_after() {
    let mut core = Core::new(FakeShells::default());
    let now = Instant::now();
    // Pushed before the terminal opens, so it is the one the new screen starts with.
    let scrollback = RuntimeCommand::Scrollback { lines: 40_000 };
    core.handle(Input::Command(scrollback), now);
    let open = RuntimeCommand::Open(start("a"));
    core.handle(Input::Command(open), now);

    let mut earlier = Vec::new();
    for n in 0..30_000 {
        let line = format!(
            "\x1b[3{}mline {n} of the output before any view\x1b[0m\r\n",
            n % 8
        );
        earlier.extend_from_slice(line.as_bytes());
    }
    output(&mut core, "a", &earlier, now);
    output(&mut core, "a", b"prompt $ \x1b[3", now);

    let wider = TerminalSize {
        cols: 100,
        rows: 30,
    };
    let attach = TerminalRequest::Attach {
        id: id("a"),
        attachment: 7,
        size: Some(wider),
        cell: NO_CELL,
    };
    let mut effects = request(&mut core, attach, now);
    effects.extend(output(&mut core, "a", b"1mred\x1b[0m after", now));
    let narrower = TerminalRequest::Resize {
        id: id("a"),
        size: SIZE,
        cell: NO_CELL,
    };
    effects.extend(request(&mut core, narrower.clone(), now));
    effects.extend(request(&mut core, narrower, now));
    let clear = TerminalRequest::Clear { id: id("a") };
    effects.extend(request(&mut core, clear, now));
    effects.extend(output(&mut core, "a", b"\r\nnext", now));

    let sent = events(&effects);
    let kinds: Vec<&str> = sent.iter().map(|event| kind(event)).collect();
    let mut lasts = Vec::new();
    for event in &sent {
        if let TerminalEvent::History { last, .. } = event {
            lasts.push(*last);
        }
    }
    assert!(
        lasts.len() >= 2,
        "30,000 lines of history take more than one part"
    );
    let (final_part, earlier_parts) = lasts.split_last().unwrap();
    assert!(
        *final_part && !earlier_parts.contains(&true),
        "only the final part is the last: {lasts:?}"
    );

    let mut expected = vec!["attached"];
    expected.extend(std::iter::repeat_n("history", lasts.len()));
    expected.extend(["output", "resized", "cleared", "output"]);
    assert_eq!(
        kinds, expected,
        "the second resize to the same size is not one"
    );
    let TerminalEvent::Attached {
        attachment, size, ..
    } = sent[0]
    else {
        unreachable!()
    };
    assert_eq!(
        (*attachment, *size),
        (7, wider),
        "the snapshot already has the size the attach asked for"
    );

    let mut view = None;
    apply(&sent, &mut view);
    let runtime_side = core.terminal(&id("a")).unwrap();
    assert_eq!(encoded(view.as_ref().unwrap()), encoded(runtime_side));
    assert_eq!(
        core.shells_mut().resized,
        vec![(id("a"), wider), (id("a"), SIZE)]
    );
}

#[test]
fn only_the_newest_attach_of_a_terminal_is_sent_anything() {
    let (mut core, now) = opened(&["a", "b"]);
    assert!(events(&output(&mut core, "a", b"before any view", now)).is_empty());

    request(
        &mut core,
        TerminalRequest::Attach {
            id: id("a"),
            attachment: 1,
            size: None,
            cell: NO_CELL,
        },
        now,
    );
    // A new size with the new attach: the view being replaced is not told about it.
    let wider = TerminalSize {
        cols: 120,
        rows: 40,
    };
    let reattach = TerminalRequest::Attach {
        id: id("a"),
        attachment: 2,
        size: Some(wider),
        cell: NO_CELL,
    };
    let again = request(&mut core, reattach, now);
    for event in events(&again) {
        match event {
            TerminalEvent::Attached { attachment, .. }
            | TerminalEvent::History { attachment, .. } => assert_eq!(*attachment, 2),
            other => panic!("unexpected {other:?}"),
        }
    }

    request(&mut core, TerminalRequest::Detach { id: id("a") }, now);
    let after_detach = output(&mut core, "a", b"nobody watching", now);
    assert!(events(&after_detach).is_empty());
    assert!(events(&output(&mut core, "b", b"never attached", now)).is_empty());
}

#[test]
fn output_goes_back_to_the_shell_budget_now_only_when_no_view_will_write_it() {
    let (mut core, now) = opened(&["watched", "unwatched"]);
    request(
        &mut core,
        TerminalRequest::Attach {
            id: id("watched"),
            attachment: 1,
            size: None,
            cell: NO_CELL,
        },
        now,
    );

    let watched = output(&mut core, "watched", b"0123456789", now);
    assert!(
        !watched
            .iter()
            .any(|effect| matches!(effect, Effect::Parsed { .. }))
    );
    assert!(
        events(&watched)
            .iter()
            .any(|event| matches!(event, TerminalEvent::Output { .. }))
    );

    let unwatched = output(&mut core, "unwatched", b"0123456789", now);
    assert!(unwatched.contains(&Effect::Parsed {
        id: id("unwatched"),
        bytes: 10
    }));
}

#[test]
fn an_exit_ends_the_view_after_the_last_output_and_a_later_attach_is_ended_at_once() {
    let (mut core, now) = opened(&["a"]);
    request(
        &mut core,
        TerminalRequest::Attach {
            id: id("a"),
            attachment: 1,
            size: None,
            cell: NO_CELL,
        },
        now,
    );
    let mut effects = output(&mut core, "a", b"logout\r\n", now);
    effects.extend(core.handle(
        Input::Exited {
            id: id("a"),
            code: 3,
        },
        now,
    ));

    let kinds: Vec<&str> = events(&effects).iter().map(|event| kind(event)).collect();
    assert_eq!(kinds, ["output", "end"]);
    assert!(reports(&effects).contains(&&RuntimeReport::Exited {
        id: id("a"),
        code: 3
    }));

    // "a" has exited; "never-opened" never existed.
    for name in ["a", "never-opened"] {
        let late = request(
            &mut core,
            TerminalRequest::Attach {
                id: id(name),
                attachment: 2,
                size: None,
                cell: NO_CELL,
            },
            now,
        );
        assert_eq!(late, [Effect::Event(TerminalEvent::End { id: id(name) })]);
    }
}

#[test]
fn opening_starts_one_shell_per_id_where_it_was_asked() {
    let (mut core, now) = opened(&["first"]);

    let again = core.handle(Input::Command(RuntimeCommand::Open(start("first"))), now);
    assert!(again.is_empty());

    let mut beside = start("beside");
    beside.directory = Some("/repo/subdir".into());
    beside.command = Some("claude --resume x\r".into());
    let effects = core.handle(Input::Command(RuntimeCommand::Open(beside)), now);
    assert_eq!(
        reports(&effects),
        [&RuntimeReport::Started {
            id: id("beside"),
            directory: "/repo/subdir".into()
        }]
    );
    let typed = core.shells_mut().written.last().unwrap().clone();
    assert_eq!(typed, (id("beside"), b"claude --resume x\r".to_vec()));

    core.shells_mut().refuse.insert(id("broken"));
    let refused = core.handle(Input::Command(RuntimeCommand::Open(start("broken"))), now);
    assert_eq!(
        reports(&refused),
        [&RuntimeReport::Exited {
            id: id("broken"),
            code: 1
        }]
    );

    let started: Vec<TerminalId> = core
        .shells_mut()
        .started
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(started, [id("first"), id("beside"), id("broken")]);
}

#[test]
fn a_title_is_reported_only_when_it_changes() {
    let (mut core, now) = opened(&["a"]);
    let first = output(&mut core, "a", b"\x1b]2;claude\x07", now);
    assert_eq!(
        reports(&first),
        [&RuntimeReport::Titled {
            id: id("a"),
            title: "claude".into()
        }]
    );
    assert!(reports(&output(&mut core, "a", b"\x1b]2;claude\x07", now)).is_empty());
    let renamed = output(&mut core, "a", b"\x1b]0;claude: tests\x07", now);
    let expected = RuntimeReport::Titled {
        id: id("a"),
        title: "claude: tests".into(),
    };
    assert_eq!(reports(&renamed), [&expected]);
}

#[test]
fn settings_pushed_while_a_terminal_is_open_reach_it_as_if_pushed_before_it_opened() {
    let (mut core, now) = opened(&["open-first"]);
    let mut colors = TerminalColors {
        foreground: Rgb { r: 1, g: 2, b: 3 },
        background: Rgb {
            r: 0x19,
            g: 0x19,
            b: 0x18,
        },
        cursor: Rgb { r: 4, g: 5, b: 6 },
        cursor_text: Rgb { r: 7, g: 8, b: 9 },
        selection: Rgb { r: 1, g: 1, b: 1 },
        ansi: [Rgb { r: 0, g: 0, b: 0 }; 16],
    };
    colors.ansi[1] = Rgb {
        r: 0xf0,
        g: 0x64,
        b: 0x6c,
    };
    core.handle(Input::Command(RuntimeCommand::Colors(colors)), now);
    let scrollback = RuntimeCommand::Scrollback { lines: 100 };
    core.handle(Input::Command(scrollback), now);
    core.handle(
        Input::Command(RuntimeCommand::Open(start("open-after"))),
        now,
    );

    // Far more history than either limit keeps, so a terminal still on the first limit holds more of it.
    let mut history = Vec::new();
    for n in 0..5_000 {
        history.extend_from_slice(format!("\x1b[31mline {n}\x1b[0m\r\n").as_bytes());
    }
    for name in ["open-first", "open-after"] {
        output(&mut core, name, &history, now);
    }
    let first = core.terminal(&id("open-first")).unwrap();
    let after = core.terminal(&id("open-after")).unwrap();
    assert_eq!(encoded(first), encoded(after));

    output(&mut core, "open-first", b"\x1b]11;?\x07", now);
    let (to, answer) = core.shells_mut().written.last().unwrap().clone();
    assert_eq!(to, id("open-first"));
    assert_eq!(answer, b"\x1b]11;rgb:1919/1919/1818\x07".to_vec());
}

#[test]
fn a_directory_is_read_at_the_prompt_at_most_every_200_ms_and_reported_on_a_change() {
    let (mut core, start_time) = opened(&["a"]);
    let changed = |effects: &[Effect]| -> Vec<String> {
        let mut directories = Vec::new();
        for report in reports(effects) {
            if let RuntimeReport::DirectoryChanged { directory, .. } = report {
                directories.push(directory.clone());
            }
        }
        directories
    };

    assert!(
        changed(&output(&mut core, "a", b"$ ", start_time)).is_empty(),
        "still where it started"
    );

    core.shells_mut().directories.insert(id("a"), "/tmp".into());
    let soon = start_time + Duration::from_millis(50);
    assert!(
        changed(&output(&mut core, "a", b"cd /tmp\r\n$ ", soon)).is_empty(),
        "inside the floor"
    );
    assert_eq!(
        core.next_deadline(),
        Some(start_time + Duration::from_millis(200))
    );
    let at_deadline = start_time + Duration::from_millis(200);
    assert_eq!(changed(&core.tick(at_deadline)), ["/tmp"]);
    assert_eq!(core.next_deadline(), None);

    core.shells_mut().busy.insert(id("a"));
    core.shells_mut()
        .directories
        .insert(id("a"), "/elsewhere".into());
    let later = start_time + Duration::from_secs(1);
    assert!(
        changed(&output(&mut core, "a", b"a program printing", later)).is_empty(),
        "a running program is not the shell"
    );
}

#[test]
fn a_program_that_ends_between_prompt_checks_still_clears_its_status() {
    let (mut core, start) = opened(&["a"]);
    let enable = RuntimeCommand::ProgramStatusEnabled(true);
    core.handle(Input::Command(enable), start);
    output(&mut core, "a", b"$ ", start);
    let terminal = id("a");
    core.shells_mut().busy.insert(terminal.clone());
    let working = b"\x1b]7501;state=working:app=example\x07";
    let during = start + Duration::from_millis(50);
    output(&mut core, "a", working, during);
    core.shells_mut().busy.remove(&terminal);
    let prompt = start + Duration::from_millis(100);
    output(&mut core, "a", b"$ ", prompt);
    let due = core.next_deadline().unwrap();
    let effects = core.tick(due);
    let observed = reports(&effects);
    assert!(matches!(
        observed.as_slice(),
        [RuntimeReport::ProgramStatus { status, .. }]
            if status.state == ProgramState::Clear && status.record_id.is_empty()
    ));
}

#[test]
fn a_shell_leaving_and_regaining_its_prompt_is_reported_once_each_way() {
    let (mut core, start_time) = opened(&["a"]);
    let changes = |effects: &[Effect]| -> Vec<bool> {
        let mut values = Vec::new();
        for report in reports(effects) {
            if let RuntimeReport::PromptChanged { at_prompt, .. } = report {
                values.push(*at_prompt);
            }
        }
        values
    };
    let second = |n: u64| start_time + Duration::from_secs(n);

    assert!(changes(&output(&mut core, "a", b"$ ", second(1))).is_empty());

    core.shells_mut().busy.insert(id("a"));
    assert_eq!(
        changes(&output(&mut core, "a", b"claude", second(2))),
        [false]
    );
    assert!(changes(&output(&mut core, "a", b"more", second(3))).is_empty());

    core.shells_mut().busy.remove(&id("a"));
    assert_eq!(changes(&output(&mut core, "a", b"$ ", second(4))), [true]);
}

#[test]
fn a_typed_line_is_submitted_and_the_screen_answers_programs_itself() {
    let mut core = Core::new(FakeShells::default());
    let now = Instant::now();
    // Pushed before the terminal opens, so the new screen answers from them.
    let mut colors = TerminalColors {
        foreground: Rgb {
            r: 0xd6,
            g: 0xd0,
            b: 0xc9,
        },
        background: Rgb {
            r: 0x19,
            g: 0x19,
            b: 0x18,
        },
        cursor: Rgb {
            r: 0xec,
            g: 0xe7,
            b: 0xe1,
        },
        cursor_text: Rgb {
            r: 0x19,
            g: 0x19,
            b: 0x18,
        },
        selection: Rgb {
            r: 0x3a,
            g: 0x38,
            b: 0x36,
        },
        ansi: [Rgb { r: 0, g: 0, b: 0 }; 16],
    };
    colors.ansi[1] = Rgb {
        r: 0xf0,
        g: 0x64,
        b: 0x6c,
    };
    core.handle(Input::Command(RuntimeCommand::Colors(colors)), now);
    core.handle(Input::Command(RuntimeCommand::Open(start("a"))), now);

    let line = TerminalRequest::Write {
        id: id("a"),
        data: b"ls\r".to_vec(),
    };
    let typed = request(&mut core, line, now);
    assert_eq!(reports(&typed), [&RuntimeReport::Submitted { id: id("a") }]);
    let key = TerminalRequest::Write {
        id: id("a"),
        data: b"l".to_vec(),
    };
    let unsubmitted = request(&mut core, key, now);
    assert!(reports(&unsubmitted).is_empty());

    let asked = output(&mut core, "a", b"\x1b[6n\x1b]11;?\x07", now);
    assert!(
        reports(&asked).is_empty(),
        "an answer to a program is not a submitted line"
    );
    let written = &core.shells_mut().written;
    let (to, answer) = written.last().unwrap().clone();
    assert_eq!(to, id("a"));
    assert_eq!(answer, b"\x1b[1;1R\x1b]11;rgb:1919/1919/1818\x07".to_vec());
}

#[test]
fn a_hook_belongs_to_the_terminal_of_its_nearest_shell() {
    let (mut core, now) = opened(&["outer", "inner"]);
    core.shells_mut().pids.insert(id("outer"), 100);
    core.shells_mut().pids.insert(id("inner"), 200);

    let ask = |pids: Vec<u32>| RuntimeCommand::Ask {
        ask: 9,
        query: RuntimeQuery::TerminalForPids { pids },
    };
    let nearest = core.handle(Input::Command(ask(vec![300, 200, 150, 100])), now);
    assert_eq!(
        reports(&nearest),
        [&RuntimeReport::Answer {
            ask: 9,
            value: RuntimeAnswer::Terminal(Some(id("inner")))
        }]
    );
    let none = core.handle(Input::Command(ask(vec![1, 2])), now);
    assert_eq!(
        reports(&none),
        [&RuntimeReport::Answer {
            ask: 9,
            value: RuntimeAnswer::Terminal(None)
        }]
    );
}

#[test]
fn a_size_report_in_pixels_is_answered_from_the_last_cell_size_a_view_gave() {
    let (mut core, now) = opened(&["a"]);
    let size_reports = b"\x1b[16t\x1b[14t";
    let answer = |core: &mut Core<FakeShells>| core.shells_mut().written.last().unwrap().1.clone();

    let narrow_font = CellSize {
        width_px: 9,
        height_px: 18,
    };
    let resize = TerminalRequest::Resize {
        id: id("a"),
        size: SIZE,
        cell: narrow_font,
    };
    request(&mut core, resize, now);
    output(&mut core, "a", size_reports, now);
    // A cell of 9 by 18, and 80 by 24 of them: 720 by 432.
    assert_eq!(answer(&mut core), b"\x1b[6;18;9t\x1b[4;432;720t".to_vec());

    let wide_font = CellSize {
        width_px: 10,
        height_px: 20,
    };
    let attach = TerminalRequest::Attach {
        id: id("a"),
        attachment: 1,
        size: None,
        cell: wide_font,
    };
    let attached = request(&mut core, attach, now);
    output(&mut core, "a", size_reports, now);
    assert_eq!(answer(&mut core), b"\x1b[6;20;10t\x1b[4;480;800t".to_vec());

    let resized: Vec<&TerminalEvent> = events(&attached)
        .into_iter()
        .filter(|event| matches!(event, TerminalEvent::Resized { .. }))
        .collect();
    assert!(resized.is_empty(), "a new cell alone is not a new size");
    assert!(
        core.shells_mut().resized.is_empty(),
        "nor does the shell hear of it"
    );
}

fn cursor_of(terminal: &Terminal) -> (taco_ghostty::render::CursorShape, bool) {
    let mut state = taco_ghostty::render::RenderState::new().unwrap();
    let frame = state.update(terminal).unwrap();
    let cursor = frame.cursor().unwrap();
    (cursor.shape, cursor.blinking)
}

fn push_cursor_defaults(
    core: &mut Core<FakeShells>,
    shape: CursorShape,
    blink: bool,
    now: Instant,
) -> Vec<Effect> {
    let defaults = RuntimeCommand::CursorDefaults { shape, blink };
    core.handle(Input::Command(defaults), now)
}

/// A terminal with the given defaults pushed before it opens, and a view attached to it.
fn attached_with_defaults(shape: CursorShape) -> (Core<FakeShells>, Instant, Option<Terminal>) {
    let mut core = Core::new(FakeShells::default());
    let now = Instant::now();
    push_cursor_defaults(&mut core, shape, false, now);
    core.handle(Input::Command(RuntimeCommand::Open(start("a"))), now);
    let attach = TerminalRequest::Attach {
        id: id("a"),
        attachment: 1,
        size: None,
        cell: NO_CELL,
    };
    let effects = request(&mut core, attach, now);
    let mut view = None;
    apply(&events(&effects), &mut view);
    (core, now, view)
}

#[test]
fn the_cursor_follows_the_settings_until_a_program_chooses_a_shape_and_again_once_it_gives_it_back()
{
    use taco_ghostty::render::CursorShape as Shown;
    let runtime_cursor = |core: &Core<FakeShells>| cursor_of(core.terminal(&id("a")).unwrap());
    let (mut core, now, mut view) = attached_with_defaults(CursorShape::Bar);
    assert_eq!(runtime_cursor(&core), (Shown::Bar, false));
    assert_eq!(cursor_of(view.as_ref().unwrap()), (Shown::Bar, false));

    let changed = push_cursor_defaults(&mut core, CursorShape::Underline, true, now);
    apply(&events(&changed), &mut view);
    assert_eq!(runtime_cursor(&core), (Shown::Underline, true));
    assert_eq!(cursor_of(view.as_ref().unwrap()), (Shown::Underline, true));

    // A shape chosen and given back follows the settings again.
    let chose_and_gave_back = output(&mut core, "a", b"\x1b[2 q\x1b[0 q", now);
    apply(&events(&chose_and_gave_back), &mut view);
    assert_eq!(cursor_of(view.as_ref().unwrap()).0, Shown::Underline);

    // A steady block the program keeps outlasts a settings change, on both sides.
    let chose = output(&mut core, "a", b"\x1b[2 q", now);
    apply(&events(&chose), &mut view);
    let changed = push_cursor_defaults(&mut core, CursorShape::Bar, false, now);
    let sent = events(&changed);
    let kinds: Vec<&str> = sent.iter().map(|event| kind(event)).collect();
    assert_eq!(
        kinds,
        ["cursor defaults"],
        "no reset for a terminal whose program chose"
    );
    apply(&sent, &mut view);
    assert_eq!(runtime_cursor(&core).0, Shown::Block);
    assert_eq!(cursor_of(view.as_ref().unwrap()).0, Shown::Block);

    // A fresh view, as on switching back. Once the program gives its shape back it shows Bar, not the library's own block, so a view that missed the defaults would show.
    let again = TerminalRequest::Attach {
        id: id("a"),
        attachment: 2,
        size: None,
        cell: NO_CELL,
    };
    let reattached = request(&mut core, again, now);
    let mut fresh = None;
    apply(&events(&reattached), &mut fresh);
    assert_eq!(cursor_of(fresh.as_ref().unwrap()).0, Shown::Block);
    let gave_back = output(&mut core, "a", b"\x1b[0 q", now);
    apply(&events(&gave_back), &mut fresh);
    assert_eq!(cursor_of(fresh.as_ref().unwrap()).0, Shown::Bar);
}
