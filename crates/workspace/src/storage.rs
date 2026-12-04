use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use taco_protocol::HarnessId;

use crate::history::SessionKey;
use crate::save::{SAVE_VERSION, read_saved, version_of};

const SAVE_FILE: &str = "workspace.json";
const TEMPORARY_FILE: &str = "workspace.json.tmp";
const AGENT_MAP_FILE: &str = "agent-map.json";
const AGENT_MAP_TEMPORARY_FILE: &str = "agent-map.json.tmp";
/// Where a save this build cannot read, such as one from a newer build, is kept when it is replaced.
pub const UNREADABLE_COPY_FILE: &str = "workspace.unreadable.json";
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
}

/// Storage in the app's config directory.
pub struct FileStorage {
    directory: PathBuf,
}

fn is_safe_name(name: &str) -> bool {
    let safe = name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_');
    !name.is_empty() && safe
}

fn replace_privately(path: &Path, temporary: &Path, text: &str) -> bool {
    // a file's mode is set only when it is created, so a temporary file left by a crash goes first
    let _ = fs::remove_file(temporary);
    let mut writing = private_file();
    writing.write(true).create_new(true);
    let Ok(mut file) = writing.open(temporary) else {
        return false;
    };
    if file.write_all(text.as_bytes()).is_err() {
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

/// The copy a file this build did not write needs before it is replaced, or none for our own save.
fn copy_for(replaced: &[u8]) -> Option<&'static str> {
    let Ok(text) = std::str::from_utf8(replaced) else {
        return Some(UNREADABLE_COPY_FILE);
    };
    let version = version_of(text);
    let ours = version == Some(SAVE_VERSION) && read_saved(text).is_some();
    if ours {
        return None;
    }
    Some(UNREADABLE_COPY_FILE)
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
        FileStorage { directory }
    }

    fn activity_path(&self, session: &SessionKey, suffix: &str) -> Option<PathBuf> {
        let HarnessId(harness) = &session.harness;
        let session_id = &session.session_id;
        if !is_safe_name(harness) || !is_safe_name(session_id) {
            return None;
        }
        let folder = self.directory.join(ACTIVITY_DIRECTORY);
        let harness_folder = folder.join(harness);
        let name = format!("{session_id}{suffix}");
        Some(harness_folder.join(name))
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
        let path = self.directory.join(SAVE_FILE);
        if let Ok(replaced) = fs::read(&path)
            && let Some(copy_name) = copy_for(&replaced)
        {
            let copy = self.directory.join(copy_name);
            // the original stays until its copy is safe
            if fs::write(copy, &replaced).is_err() {
                return false;
            }
        }
        let temporary = self.directory.join(TEMPORARY_FILE);
        // the rename makes the write whole or nothing, so a quit mid-write never leaves half a file
        replace_privately(&path, &temporary, text)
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
        let Some(path) = self.log_path(session) else {
            return false;
        };
        create_folder_of(&path);
        let temporary = path.with_extension(LOG_TEMPORARY_EXTENSION);
        let mut text = String::new();
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        replace_privately(&path, &temporary, &text)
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
        let Some(path) = self.state_path(session) else {
            return false;
        };
        create_folder_of(&path);
        let temporary = path.with_extension(STATE_TEMPORARY_EXTENSION);
        replace_privately(&path, &temporary, text)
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
        let path = self.directory.join(AGENT_MAP_FILE);
        let temporary = self.directory.join(AGENT_MAP_TEMPORARY_FILE);
        replace_privately(&path, &temporary, text)
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    const OURS: &str = r#"{"version":2,"rows":[{}]}"#;

    #[test]
    fn a_file_this_build_did_not_write_is_kept_beside_the_new_save_before_it_is_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let save = directory.path().join(SAVE_FILE);
        let mut storage = FileStorage::new(directory.path().to_path_buf());
        assert_eq!(storage.read_save(), None);
        assert!(storage.write_save(OURS));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&save).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "readable by the user's own account only");
        }

        let unreadable_copy = directory.path().join(UNREADABLE_COPY_FILE);
        assert!(storage.write_save(OURS));
        assert!(!unreadable_copy.exists(), "our own save is not copied");
        let electron = r#"{"version":1,"groups":[]}"#;
        let no_rows = r#"{"version":2}"#;
        for unreadable in [electron, no_rows, r#"{"version":3,"rows":[]}"#, "not json"] {
            fs::write(&save, unreadable).unwrap();
            assert!(storage.write_save(OURS));
            assert_eq!(fs::read_to_string(&unreadable_copy).unwrap(), unreadable);
        }
        assert_eq!(storage.read_save().as_deref(), Some(OURS));

        // a copy that cannot be written leaves the original where it was
        fs::write(&save, electron).unwrap();
        fs::remove_file(&unreadable_copy).unwrap();
        fs::create_dir(&unreadable_copy).unwrap();
        assert!(!storage.write_save(OURS));
        assert_eq!(fs::read_to_string(&save).unwrap(), electron);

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
