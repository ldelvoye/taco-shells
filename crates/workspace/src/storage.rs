use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use taco_protocol::HarnessId;

use crate::agent_map::read_map;
use crate::board::read_state;
use crate::history::SessionKey;
use crate::log::is_entry;
use crate::save::read_saved;
use crate::stored::Stored;

const SAVE_FILE: &str = "workspace.json";
const TEMPORARY_FILE: &str = "workspace.json.tmp";
const AGENT_MAP_FILE: &str = "agent-map.json";
const AGENT_MAP_TEMPORARY_FILE: &str = "agent-map.json.tmp";
/// The folder of the config directory that holds copies of stored files this build replaced without being able to read them.
pub const KEPT_DIRECTORY: &str = "kept";
/// The folder of the config directory that holds one Agent Activity log per agent session.
pub const ACTIVITY_DIRECTORY: &str = "activity";
const LOG_SUFFIX: &str = ".jsonl";
const LOG_TEMPORARY_EXTENSION: &str = "jsonl.tmp";
const STATE_SUFFIX: &str = ".state.json";
const STATE_TEMPORARY_EXTENSION: &str = "json.tmp";
const ACTIVITY_SUFFIXES: [&str; 2] = [LOG_SUFFIX, STATE_SUFFIX];
#[cfg(unix)]
const PRIVATE_FILE_MODE: u32 = 0o600;
#[cfg(unix)]
const PRIVATE_FOLDER_MODE: u32 = 0o700;

/// Where the workspace keeps what outlives a launch.
pub trait Storage: Send {
    /// The save file's text, or none when there is none to read.
    fn read_save(&self) -> Option<String>;
    /// Replaces the save file, and says whether it did; the workspace tries a failed save again.
    fn write_save(&mut self, text: &str) -> bool;
    /// The lines of a session's activity log, oldest first; empty when it has no log.
    fn read_log(&self, session: &SessionKey) -> Vec<String>;
    /// Adds a line to a session's log, and says whether it did; the workspace rewrites a log whose append failed.
    fn append_log(&mut self, session: &SessionKey, line: &str) -> bool;
    /// Replaces a session's log with these lines, and says whether it did.
    fn rewrite_log(&mut self, session: &SessionKey, lines: &[String]) -> bool;
    fn delete_log(&mut self, session: &SessionKey);
    /// The text of a session's activity state file, which holds its now line and Shared, or none when it has none.
    fn read_state(&self, session: &SessionKey) -> Option<String>;
    /// Replaces a session's state file, and says whether it did.
    fn write_state(&mut self, session: &SessionKey, text: &str) -> bool;
    fn delete_state(&mut self, session: &SessionKey);
    /// Every session that has a log or a state file.
    fn activity_sessions(&self) -> Vec<SessionKey>;
    /// When a session's log or state file was last written, in milliseconds since the epoch; none when it cannot be told.
    fn activity_written_ms(&self, session: &SessionKey) -> Option<u64>;
    /// Deletes every file directly inside the activity folder, where the one-log-per-terminal layout kept its files and no session's are.
    fn delete_terminal_activity(&mut self);
    /// The agent map file's text, or none when there is none to read.
    fn read_agent_map(&self) -> Option<String>;
    /// Replaces the agent map file, and says whether it did.
    fn write_agent_map(&mut self, text: &str) -> bool;
    /// Deletes every kept copy last written before `before_ms`, in milliseconds since the epoch.
    fn sweep_kept(&mut self, before_ms: u64);
}

/// Storage in the app's config directory.
pub struct FileStorage {
    directory: PathBuf,
    /// The stored files this run has already written, which need no check before the next replace.
    written: HashSet<PathBuf>,
}

fn is_safe_name(name: &str) -> bool {
    let safe = name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_');
    !name.is_empty() && safe
}

fn replace_privately(path: &Path, temporary: &Path, content: &[u8]) -> bool {
    // a file's mode is set only when it is created, so a temporary file left by a crash goes first
    let _ = fs::remove_file(temporary);
    let mut writing = private_file();
    writing.write(true).create_new(true);
    let Ok(mut file) = writing.open(temporary) else {
        return false;
    };
    if file.write_all(content).is_err() {
        return false;
    }
    let renamed = fs::rename(temporary, path).is_ok();
    if !renamed {
        let _ = fs::remove_file(temporary);
    }
    renamed
}

// A log holds what the user typed to an agent and the commands it ran, and the save its folders and session ids, so on
// Unix only their own account can read them.
fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(PRIVATE_FILE_MODE);
    }
    options
}

fn create_private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(PRIVATE_FOLDER_MODE);
    }
    builder.create(folder)
}

fn ends_a_line(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return true;
    };
    if file.seek(SeekFrom::End(-1)).is_err() {
        return true;
    }
    let mut last = [0u8; 1];
    let read = file.read_exact(&mut last);
    read.is_err() || last[0] == b'\n'
}

fn reads_whole<T>(bytes: &[u8], read: fn(&str) -> Stored<T>) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let outcome = read(text);
    matches!(outcome, Stored::Read(_))
}

fn save_reads_whole(bytes: &[u8]) -> bool {
    reads_whole(bytes, read_saved)
}

fn agent_map_reads_whole(bytes: &[u8]) -> bool {
    reads_whole(bytes, read_map)
}

fn state_reads_whole(bytes: &[u8]) -> bool {
    reads_whole(bytes, read_state)
}

fn log_reads_whole(bytes: &[u8]) -> bool {
    let lines = bytes.split(|byte| *byte == b'\n');
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            return false;
        };
        if !is_entry(text) {
            return false;
        }
    }
    true
}

fn remove_files_written_before(folder: &Path, before_ms: u64) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_folder {
            remove_files_written_before(&path, before_ms);
            continue;
        }
        let Some(written) = modified_ms(&path) else {
            continue;
        };
        if written < before_ms {
            let _ = fs::remove_file(path);
        }
    }
}

fn create_folder_of(path: &Path) {
    if let Some(folder) = path.parent() {
        let _ = create_private_folder(folder);
    }
}

fn sessions_in(harness_folder: &Path, harness: &str, sessions: &mut BTreeSet<SessionKey>) {
    let Ok(entries) = fs::read_dir(harness_folder) else {
        return;
    };
    let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    for name in names {
        for suffix in ACTIVITY_SUFFIXES {
            if let Some(session_id) = name.strip_suffix(suffix) {
                let session = SessionKey {
                    harness: HarnessId(harness.to_string()),
                    session_id: session_id.to_string(),
                };
                sessions.insert(session);
            }
        }
    }
}

fn modified_ms(path: &Path) -> Option<u64> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let since_epoch = modified.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since_epoch.as_millis()).ok()
}

impl FileStorage {
    pub fn new(directory: PathBuf) -> Self {
        FileStorage {
            directory,
            written: HashSet::new(),
        }
    }

    fn activity_relative(session: &SessionKey, suffix: &str) -> Option<PathBuf> {
        let HarnessId(harness) = &session.harness;
        let session_id = &session.session_id;
        if !is_safe_name(harness) || !is_safe_name(session_id) {
            return None;
        }
        let folder = Path::new(ACTIVITY_DIRECTORY);
        let harness_folder = folder.join(harness);
        let name = format!("{session_id}{suffix}");
        Some(harness_folder.join(name))
    }

    fn activity_path(&self, session: &SessionKey, suffix: &str) -> Option<PathBuf> {
        let relative = Self::activity_relative(session, suffix)?;
        Some(self.directory.join(relative))
    }

    fn replace_recorded(&mut self, relative: PathBuf, temporary: &Path, content: &[u8]) -> bool {
        let path = self.directory.join(&relative);
        let replaced = replace_privately(&path, temporary, content);
        if replaced {
            self.written.insert(relative);
        }
        replaced
    }

    // Whether the file may now be replaced: it is missing, this build reads it, or its copy is under kept/.
    fn keep_aside(&self, relative: &Path, reads_whole: fn(&[u8]) -> bool) -> bool {
        if self.written.contains(relative) {
            return true;
        }
        let path = self.directory.join(relative);
        let replaced = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        };
        if reads_whole(&replaced) {
            return true;
        }
        let kept_folder = self.directory.join(KEPT_DIRECTORY);
        let copy = kept_folder.join(relative);
        create_folder_of(&copy);
        let mut temporary_name = copy.clone().into_os_string();
        temporary_name.push(".tmp");
        let temporary = PathBuf::from(temporary_name);
        // the original stays until its copy is safe
        replace_privately(&copy, &temporary, &replaced)
    }

    fn log_path(&self, session: &SessionKey) -> Option<PathBuf> {
        self.activity_path(session, LOG_SUFFIX)
    }

    fn state_path(&self, session: &SessionKey) -> Option<PathBuf> {
        self.activity_path(session, STATE_SUFFIX)
    }
}

impl Storage for FileStorage {
    fn read_save(&self) -> Option<String> {
        let path = self.directory.join(SAVE_FILE);
        fs::read_to_string(path).ok()
    }

    fn write_save(&mut self, text: &str) -> bool {
        let relative = PathBuf::from(SAVE_FILE);
        if !self.keep_aside(&relative, save_reads_whole) {
            return false;
        }
        let temporary = self.directory.join(TEMPORARY_FILE);
        // the rename makes the write whole or nothing, so a quit mid-write never leaves half a file
        self.replace_recorded(relative, &temporary, text.as_bytes())
    }

    // Read as bytes, so a crash that cut a character in half costs that line and not the whole log.
    fn read_log(&self, session: &SessionKey) -> Vec<String> {
        let Some(path) = self.log_path(session) else {
            return Vec::new();
        };
        let Ok(bytes) = fs::read(path) else {
            return Vec::new();
        };
        let lines = bytes.split(|byte| *byte == b'\n');
        let texts = lines.filter_map(|line| std::str::from_utf8(line).ok());
        let kept = texts.filter(|text| !text.is_empty()).map(str::to_string);
        kept.collect()
    }

    fn append_log(&mut self, session: &SessionKey, line: &str) -> bool {
        let Some(path) = self.log_path(session) else {
            return false;
        };
        let mut appending = private_file();
        appending.create(true).append(true);
        let mut opened = appending.open(&path);
        if opened.is_err() {
            create_folder_of(&path);
            opened = appending.open(&path);
        }
        let Ok(mut file) = opened else {
            return false;
        };
        // a line a crash cut short is ended first, so the new entry does not join it
        let mut separated = String::new();
        if !ends_a_line(&path) {
            separated.push('\n');
        }
        separated.push_str(line);
        separated.push('\n');
        file.write_all(separated.as_bytes()).is_ok()
    }

    fn rewrite_log(&mut self, session: &SessionKey, lines: &[String]) -> bool {
        let Some(relative) = Self::activity_relative(session, LOG_SUFFIX) else {
            return false;
        };
        let path = self.directory.join(&relative);
        create_folder_of(&path);
        if !self.keep_aside(&relative, log_reads_whole) {
            return false;
        }
        let temporary = path.with_extension(LOG_TEMPORARY_EXTENSION);
        let mut text = String::new();
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        self.replace_recorded(relative, &temporary, text.as_bytes())
    }

    fn delete_log(&mut self, session: &SessionKey) {
        if let Some(path) = self.log_path(session) {
            let _ = fs::remove_file(path);
        }
    }

    fn read_state(&self, session: &SessionKey) -> Option<String> {
        let path = self.state_path(session)?;
        fs::read_to_string(path).ok()
    }

    fn write_state(&mut self, session: &SessionKey, text: &str) -> bool {
        let Some(relative) = Self::activity_relative(session, STATE_SUFFIX) else {
            return false;
        };
        let path = self.directory.join(&relative);
        create_folder_of(&path);
        if !self.keep_aside(&relative, state_reads_whole) {
            return false;
        }
        let temporary = path.with_extension(STATE_TEMPORARY_EXTENSION);
        self.replace_recorded(relative, &temporary, text.as_bytes())
    }

    fn delete_state(&mut self, session: &SessionKey) {
        if let Some(path) = self.state_path(session) {
            let _ = fs::remove_file(path);
        }
    }

    fn activity_sessions(&self) -> Vec<SessionKey> {
        let folder = self.directory.join(ACTIVITY_DIRECTORY);
        let Ok(entries) = fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut sessions = BTreeSet::new();
        for entry in entries.flatten() {
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let name = entry.file_name();
            let Some(harness) = name.to_str() else {
                continue;
            };
            if is_folder && is_safe_name(harness) {
                let harness_folder = entry.path();
                sessions_in(&harness_folder, harness, &mut sessions);
            }
        }
        sessions.into_iter().collect()
    }

    fn activity_written_ms(&self, session: &SessionKey) -> Option<u64> {
        let paths = [self.log_path(session), self.state_path(session)];
        let existing = paths.into_iter().flatten();
        let times = existing.filter_map(|path| modified_ms(&path));
        times.max()
    }

    fn delete_terminal_activity(&mut self) {
        let folder = self.directory.join(ACTIVITY_DIRECTORY);
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            if is_file {
                let path = entry.path();
                let _ = fs::remove_file(path);
            }
        }
    }

    fn read_agent_map(&self) -> Option<String> {
        let path = self.directory.join(AGENT_MAP_FILE);
        fs::read_to_string(path).ok()
    }

    fn write_agent_map(&mut self, text: &str) -> bool {
        let relative = PathBuf::from(AGENT_MAP_FILE);
        if !self.keep_aside(&relative, agent_map_reads_whole) {
            return false;
        }
        let temporary = self.directory.join(AGENT_MAP_TEMPORARY_FILE);
        self.replace_recorded(relative, &temporary, text.as_bytes())
    }

    fn sweep_kept(&mut self, before_ms: u64) {
        let folder = self.directory.join(KEPT_DIRECTORY);
        remove_files_written_before(&folder, before_ms);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use taco_protocol::{ActivityEntry, ActivityKind, Author};

    use super::*;
    use crate::log::line_of;

    const OURS: &str = r#"{"version":2,"rows":[{}]}"#;

    #[test]
    fn a_file_this_build_cannot_read_is_copied_to_kept_before_it_is_replaced() {
        type Write = fn(&mut FileStorage, &str) -> bool;
        let directory = tempfile::tempdir().unwrap();
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        assert_eq!(storage.read_save(), None);
        let not_utf8: &[u8] = &[0xff, 0xfe, 0xfd];
        let cases: [(&str, &str, [&[u8]; 5], Write); 3] = [
            (
                SAVE_FILE,
                OURS,
                [
                    br#"{"version":1,"groups":[]}"#,
                    br#"{"version":2}"#,
                    br#"{"version":3,"rows":[]}"#,
                    b"not json",
                    not_utf8,
                ],
                |storage, text| storage.write_save(text),
            ),
            (
                AGENT_MAP_FILE,
                r#"{"version":3,"map":{"agents":[],"talks":[]}}"#,
                [
                    br#"{"version":2,"map":{"agents":[],"talks":[]}}"#,
                    br#"{"version":3,"map":{"agents":"none"}}"#,
                    br#"{"version":4,"map":{}}"#,
                    b"not json",
                    not_utf8,
                ],
                |storage, text| storage.write_agent_map(text),
            ),
            (
                "activity/claude/s1.state.json",
                r#"{"version":1}"#,
                [
                    br#"{"version":0}"#,
                    br#"{"version":1,"shared":"none"}"#,
                    br#"{"version":2}"#,
                    b"not json",
                    not_utf8,
                ],
                |storage, text| storage.write_state(&session("claude", "s1"), text),
            ),
        ];
        for (relative, ours, unreadable, write) in cases {
            let file = directory.path().join(relative);
            let copy = directory.path().join(KEPT_DIRECTORY).join(relative);
            assert!(write(&mut storage, ours));
            let mut relaunched = FileStorage::new(directory.path().to_path_buf());
            assert!(write(&mut relaunched, ours));
            assert!(!copy.exists(), "our own file is not copied");
            for bytes in unreadable {
                fs::write(&file, bytes).unwrap();
                let mut relaunched = FileStorage::new(directory.path().to_path_buf());
                assert!(write(&mut relaunched, ours));
                assert_eq!(fs::read(&copy).unwrap(), bytes);
                assert_eq!(fs::read_to_string(&file).unwrap(), ours);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let kept = directory.path().join(KEPT_DIRECTORY);
            let folder_mode = fs::metadata(&kept).unwrap().permissions().mode() & 0o777;
            let copy = fs::metadata(kept.join(SAVE_FILE)).unwrap();
            let copy_mode = copy.permissions().mode() & 0o777;
            let save = fs::metadata(directory.path().join(SAVE_FILE)).unwrap();
            let save_mode = save.permissions().mode() & 0o777;
            assert_eq!(
                (folder_mode, copy_mode, save_mode),
                (0o700, 0o600, 0o600),
                "readable by the user's own account only"
            );
        }

        // a copy that cannot be written leaves the original where it was
        let map = directory.path().join(AGENT_MAP_FILE);
        let map_copy = directory.path().join(KEPT_DIRECTORY).join(AGENT_MAP_FILE);
        let newer_map = r#"{"version":4,"map":{}}"#;
        fs::write(&map, newer_map).unwrap();
        fs::remove_file(&map_copy).unwrap();
        fs::create_dir(&map_copy).unwrap();
        let ours_map = r#"{"version":3,"map":{"agents":[],"talks":[]}}"#;
        let mut relaunched = FileStorage::new(directory.path().to_path_buf());
        assert!(!relaunched.write_agent_map(ours_map));
        assert_eq!(fs::read_to_string(&map).unwrap(), newer_map);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::remove_dir(&map_copy).unwrap();
            fs::set_permissions(&map, fs::Permissions::from_mode(0o000)).unwrap();
            let mut relaunched = FileStorage::new(directory.path().to_path_buf());
            let replaced = relaunched.write_agent_map(ours_map);
            fs::set_permissions(&map, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(!replaced);
            assert_eq!(fs::read_to_string(&map).unwrap(), newer_map);
        }

        let mut gone = FileStorage::new(directory.path().join("missing"));
        assert!(!gone.write_save("{}"), "a failed write says so");
    }

    fn session(harness: &str, session_id: &str) -> SessionKey {
        SessionKey {
            harness: HarnessId(harness.into()),
            session_id: session_id.into(),
        }
    }

    #[test]
    fn a_log_with_a_line_that_is_not_an_entry_is_copied_to_kept_when_it_is_rewritten() {
        let directory = tempfile::tempdir().unwrap();
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        let logged = session("claude", "s1");
        let relative = Path::new(ACTIVITY_DIRECTORY)
            .join("claude")
            .join("s1.jsonl");
        let file = directory.path().join(&relative);
        let copy = directory.path().join(KEPT_DIRECTORY).join(&relative);
        let entry = ActivityEntry {
            seq: 0,
            at_ms: 1,
            author: Author::User,
            kind: ActivityKind::Asked { text: "hi".into() },
        };
        let line = line_of(&entry).unwrap();

        assert!(storage.rewrite_log(&logged, std::slice::from_ref(&line)));
        assert!(storage.rewrite_log(&logged, std::slice::from_ref(&line)));
        assert!(!copy.exists(), "a log of entries is not copied");

        fs::write(&file, format!("{line}\n{{\"cut")).unwrap();
        assert!(storage.append_log(&logged, &line));
        assert!(!copy.exists(), "an append never copies");
        let torn = fs::read_to_string(&file).unwrap();
        let mut relaunched = FileStorage::new(directory.path().to_path_buf());
        assert!(relaunched.rewrite_log(&logged, std::slice::from_ref(&line)));
        assert_eq!(fs::read_to_string(&copy).unwrap(), torn);
        assert_eq!(storage.read_log(&logged), vec![line.clone()]);

        let mut not_utf8 = format!("{line}\n").into_bytes();
        not_utf8.extend_from_slice(&[0xff, 0xfe]);
        fs::write(&file, &not_utf8).unwrap();
        let mut relaunched = FileStorage::new(directory.path().to_path_buf());
        assert!(relaunched.rewrite_log(&logged, std::slice::from_ref(&line)));
        assert_eq!(fs::read(&copy).unwrap(), not_utf8);
    }

    #[test]
    fn sweep_kept_removes_the_copies_written_before_the_cutoff_and_leaves_newer_ones() {
        let directory = tempfile::tempdir().unwrap();
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        let kept = directory.path().join(KEPT_DIRECTORY);
        let nested = kept.join(ACTIVITY_DIRECTORY).join("claude");
        fs::create_dir_all(&nested).unwrap();
        let old_time = UNIX_EPOCH + Duration::from_secs(1_000);
        let old = [kept.join("old.json"), nested.join("old.jsonl")];
        let new = [kept.join("new.json"), nested.join("new.jsonl")];
        for path in old.iter().chain(new.iter()) {
            fs::write(path, "copy").unwrap();
        }
        for path in &old {
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(old_time).unwrap();
        }

        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let clock_ms = u64::try_from(clock.as_millis()).unwrap();
        storage.sweep_kept(clock_ms - 3_600_000);
        assert!(old.iter().all(|path| !path.exists()));
        assert!(new.iter().all(|path| path.exists()));
    }

    #[test]
    fn a_log_is_a_file_per_session_and_an_id_unsafe_as_a_file_name_has_none() {
        let directory = tempfile::tempdir().unwrap();
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        let logged = session("claude", "3fa9c1d2-b_7");
        let activity = directory.path().join(ACTIVITY_DIRECTORY);
        let file = activity.join("claude").join("3fa9c1d2-b_7.jsonl");

        assert!(storage.append_log(&logged, "one"));
        #[cfg(unix)]
        let modes = || {
            use std::os::unix::fs::PermissionsExt;
            let activity_folder = fs::metadata(&activity).unwrap();
            let harness_folder = fs::metadata(file.parent().unwrap()).unwrap();
            let log = fs::metadata(&file).unwrap();
            (
                activity_folder.permissions().mode() & 0o777,
                harness_folder.permissions().mode() & 0o777,
                log.permissions().mode() & 0o777,
            )
        };
        #[cfg(unix)]
        assert_eq!(
            modes(),
            (0o700, 0o700, 0o600),
            "readable by the user's own account only"
        );
        assert!(storage.rewrite_log(&logged, &["two".to_string()]));
        #[cfg(unix)]
        assert_eq!(modes(), (0o700, 0o700, 0o600), "and still after a rewrite");
        assert!(storage.append_log(&logged, "three"));
        assert_eq!(storage.read_log(&logged), vec!["two", "three"]);
        assert_eq!(storage.activity_sessions(), vec![logged.clone()]);
        let written = storage.activity_written_ms(&logged).unwrap();
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let clock_ms = u64::try_from(clock.as_millis()).unwrap();
        assert!(clock_ms.abs_diff(written) < 60_000);
        assert_eq!(
            storage.activity_written_ms(&session("claude", "none")),
            None
        );

        // a crash can cut the last line short, even inside a character
        let mut torn = fs::read(&file).unwrap();
        torn.extend_from_slice("{\"seq\":9,\"kind\":\"😀".as_bytes());
        torn.truncate(torn.len() - 2);
        fs::write(&file, torn).unwrap();
        assert!(storage.append_log(&logged, "four"));
        assert_eq!(storage.read_log(&logged), vec!["two", "three", "four"]);

        let unsafe_sessions = [
            session("claude", "../escaped"),
            session("claude", ""),
            session("../escaped", "3fa9c1d2-b_7"),
            session("", "3fa9c1d2-b_7"),
        ];
        for escaping in unsafe_sessions {
            assert!(!storage.append_log(&escaping, "lost"));
            assert!(storage.read_log(&escaping).is_empty());
        }
        assert!(!directory.path().join("escaped.jsonl").exists());
        assert!(!directory.path().join("escaped").exists());

        let old_layout = activity.join("3fa9c1d2-b_7.jsonl");
        fs::write(&old_layout, "{}").unwrap();
        storage.delete_terminal_activity();
        assert!(!old_layout.exists(), "a log from one per terminal is gone");
        assert_eq!(storage.read_log(&logged), vec!["two", "three", "four"]);

        storage.delete_log(&logged);
        assert!(storage.activity_sessions().is_empty());
    }

    #[test]
    fn a_state_file_is_private_replaced_whole_and_listed_with_the_logs() {
        let directory = tempfile::tempdir().unwrap();
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        let with_log = session("claude", "s1");
        let state_only = session("claude", "s2");
        let file = directory
            .path()
            .join(ACTIVITY_DIRECTORY)
            .join("claude")
            .join("s2.state.json");

        assert!(storage.append_log(&with_log, "one"));
        assert!(storage.write_state(&with_log, r#"{"now":null}"#));
        assert!(storage.write_state(&state_only, "first"));
        assert!(storage.write_state(&state_only, "second"));
        assert_eq!(storage.read_state(&state_only).as_deref(), Some("second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "readable by the user's own account only");
        }
        assert_eq!(
            storage.activity_sessions(),
            vec![with_log.clone(), state_only.clone()],
            "each session once, with a log or only a state file"
        );

        let escaping = session("claude", "../escaped");
        assert!(!storage.write_state(&escaping, "lost"));
        storage.delete_state(&state_only);
        assert_eq!(storage.read_state(&state_only), None);
        assert_eq!(storage.activity_sessions(), vec![with_log]);
    }
}
