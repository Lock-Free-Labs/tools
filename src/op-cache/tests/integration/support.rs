//! The world that each end-to-end test of `op-cache` runs in: a repository, a
//! fake `op`, and an environment that holds nothing of the person who runs the
//! tests.

use gitscratch::testing::executable::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use tempfile::TempDir;

/// The reference that most tests read.
pub const REFERENCE: &str = "op://Private/Item/field";

/// The name of the cache file at the root of a repository.
pub const CACHE_FILENAME: &str = ".op-cache.json";

/// The body of a fake `op` for a test in which `op` must not run.
pub const OP_MUST_NOT_RUN: &str = "echo 'op must not run' >&2\nexit 1";

/// The prefix of each variable that `op` and op-cache read as a setting.
const OP_ENVIRONMENT_PREFIX: &str = "OP_";

/// One throwaway world: a git repo, a fake `op`, and private state directories.
pub struct Fixture {
    root: TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::tempdir().expect("create fixture dir");
        for dir in ["bin", "home", "state", "config", "claude", "repo"] {
            fs::create_dir_all(root.path().join(dir)).expect("create fixture subdir");
        }
        let status = childenv::fixture_command("git")
            .args(["init", "-q"])
            .current_dir(root.path().join("repo"))
            .status()
            .expect("run git init");
        assert!(status.success(), "git init failed");
        Self { root }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// Writes an executable `#!/bin/sh` script named `name` into `<fixture>/bin`.
    pub fn install_script(&self, name: &str, body: &str) {
        let script = self.path("bin").join(name);
        write_executable(&script, format!("#!/bin/sh\n{body}\n")).expect("write script");
    }

    pub fn install_fake_op(&self, body: &str) {
        self.install_script("op", body);
    }

    /// Writes an `op` that is executable but cannot start, because its
    /// interpreter is missing.
    ///
    /// A failed execve of one PATH entry makes execvp go on to the next entry,
    /// so a real `op` further along PATH would run. Thus the caller also gives
    /// the command a PATH with no other `op`.
    pub fn install_unstartable_op(&self) {
        let interpreter = unique_token("interpreter");
        let script = self.path("bin").join("op");
        write_executable(&script, format!("#!/nonexistent/{interpreter}\n")).expect("write script");
    }

    /// The audit file: `<fixture>/state/op-cache/audit.jsonl`.
    pub fn audit_file(&self) -> PathBuf {
        self.path("state").join("op-cache").join("audit.jsonl")
    }

    /// The token file: `<fixture>/config/op-cache/service-account-token`.
    pub fn token_file(&self) -> PathBuf {
        self.path("config")
            .join("op-cache")
            .join("service-account-token")
    }

    /// Writes `content` as the token file, with the mode `mode`.
    pub fn write_token_file(&self, content: impl AsRef<[u8]>, mode: u32) {
        let file = self.token_file();
        fs::create_dir_all(file.parent().expect("the token file has a directory"))
            .expect("create the token directory");
        fs::write(&file, content).expect("write the token file");
        fs::set_permissions(&file, fs::Permissions::from_mode(mode))
            .expect("set the mode of the token file");
    }

    /// Writes `session` as the Claude session file of the test process:
    /// `<fixture>/claude/sessions/<pid>.json`. The test process starts
    /// `op-cache`, so it is an ancestor that a session file can name.
    pub fn write_session_file(&self, session: &serde_json::Value) {
        let sessions = self.path("claude").join("sessions");
        fs::create_dir_all(&sessions).expect("create sessions dir");
        fs::write(
            sessions.join(format!("{}.json", std::process::id())),
            session.to_string(),
        )
        .expect("write session file");
    }

    /// A command for the real binary with the environment of
    /// [`Fixture::isolate`].
    pub fn command(&self) -> Command {
        let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_op-cache"));
        self.isolate(&mut command);
        command
    }

    /// Gives `command` a hermetic environment and the directory of the
    /// fixture repository.
    ///
    /// The function removes each `OP_` variable of the shell that runs the
    /// tests, and it points `XDG_CONFIG_HOME` into the fixture. Without this
    /// rule, a test reads the real service account token of that person, and
    /// gives it to the fake `op`.
    pub fn isolate(&self, command: &mut Command) {
        // /usr/bin holds `git`, and it can also hold a real `op`. Thus a test
        // whose fake `op` cannot start sets PATH again. The PATH of the test
        // process is never read.
        let mut path = self.path("bin").into_os_string();
        path.push(":/usr/bin:/bin");
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with(OP_ENVIRONMENT_PREFIX) {
                command.env_remove(name);
            }
        }
        command
            .env("PATH", path)
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude"))
            .env("OP_CACHE_NOTIFY", "0")
            .env_remove("ZELLIJ_SESSION_NAME")
            .env_remove("ZELLIJ_PANE_ID")
            .env_remove("TERM_PROGRAM")
            .current_dir(self.path("repo"));
    }

    pub fn read(&self, reference: &str) -> Output {
        self.command()
            .args(["read", reference])
            .output()
            .expect("run op-cache")
    }
}

/// A token no other test shares, so a leak of the value is easy to see.
pub fn unique_token(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    format!("SENTINEL-{label}-{}-{nanos}", std::process::id())
}

/// The raw text of the audit file.
pub fn audit_text(fixture: &Fixture) -> String {
    let path = fixture.audit_file();
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("no audit file at {}: {error}", path.display()))
}

/// Each line of the audit file, parsed as JSON.
pub fn records(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("bad JSON {line:?}: {e}")))
        .collect()
}
