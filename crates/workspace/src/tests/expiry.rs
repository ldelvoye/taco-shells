use taco_protocol::WorkspaceRequest;

use super::*;
use crate::activity::KEPT_LOG_MS;
use crate::workspace::SWEEP_EVERY_MS;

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
    assert_eq!(disk.kept_swept_before(), Some(next_day - KEPT_LOG_MS));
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
