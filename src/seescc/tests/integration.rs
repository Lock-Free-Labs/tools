//! End-to-end tests driving the real `seescc` binary against a stub `sccache`
//! placed on a per-test PATH, so no live sccache server is needed. Each test
//! uses its own unique tempdir (parallel-safe), and stdout is captured (a
//! pipe), which is the scripting/one-shot path.
#![cfg(unix)]

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

/// The captured sccache 0.15.0 payload (Rust hits 1718, misses 963, etc.).
const FIXTURE: &str = include_str!("fixtures/sccache-0.15.0.json");

/// Write an executable `sccache` stub into `dir` with the given shell body.
fn write_stub(dir: &Path, body: &str) {
    let path = dir.join("sccache");
    gitscratch::testing::executable::write_executable(&path, body).expect("write stub");
}

/// Run seescc with `path_value` as its PATH and `iso` as both `HOME` and
/// `XDG_CONFIG_HOME`, forwarding any extra `args`, and capturing the output.
///
/// Pointing `HOME`/`XDG_CONFIG_HOME` at a fresh empty tempdir isolates the run
/// from the developer's real `~/.config/seescc/config.toml` (or the macOS
/// `~/Library/Application Support/seescc/config.toml`), so `config::load(None)`
/// always falls back to the built-in defaults unless a `--config` arg overrides.
fn run_seescc_iso(path_value: &str, iso: &Path, args: &[&str]) -> std::process::Output {
    base_command(path_value, iso, args)
        .env_remove("COLUMNS")
        .output()
        .expect("invoke seescc")
}

/// Like [`run_seescc_iso`] but with `COLUMNS` exported into the child's
/// environment, simulating a watch-like wrapper (e.g. `viddy`/`watch`) that
/// reports the terminal width via `COLUMNS` even though it captures stdout
/// through a pipe. Used to prove the one-shot frame lays out at the wrapper's
/// width rather than the 80-column fallback.
fn run_seescc_iso_columns(
    path_value: &str,
    iso: &Path,
    columns: usize,
    args: &[&str],
) -> std::process::Output {
    base_command(path_value, iso, args)
        .env("COLUMNS", columns.to_string())
        .output()
        .expect("invoke seescc")
}

/// Build the isolated `seescc` command shared by [`run_seescc_iso`] and
/// [`run_seescc_iso_columns`]: PATH from `path_value`, `HOME`/`XDG_CONFIG_HOME`
/// pointed at `iso`, and `args` forwarded. The caller decides the `COLUMNS`
/// policy (removed vs. set) so the two width regimes stay deterministic
/// regardless of whatever `COLUMNS` the test runner itself leaked.
fn base_command(path_value: &str, iso: &Path, args: &[&str]) -> Command {
    let mut cmd = childenv::fixture_command(env!("CARGO_BIN_EXE_seescc"));
    cmd.env("PATH", path_value)
        .env("HOME", iso)
        .env("XDG_CONFIG_HOME", iso)
        .args(args);
    cmd
}

/// The display width of the header line (`sccache · …  H:MM:SS AM`) — the first
/// line of one-shot stdout. The frame right-justifies the clock against the
/// resolved width, so the header is exactly that many columns wide. The default
/// header is pure ASCII apart from the `·` separator (one char, one display
/// column), so `chars().count()` equals the display width here without pulling
/// in `unicode-width` (which the bin crate's deps don't expose to integration
/// tests).
fn header_width(stdout: &str) -> usize {
    stdout
        .lines()
        .next()
        .expect("one-shot output must have a header line")
        .chars()
        .count()
}

/// PATH that finds the stub first, then the real system PATH (so the stub's
/// own `/bin/sh` and `cat` resolve).
fn path_with_stub(dir: &Path) -> String {
    let real = std::env::var("PATH").unwrap_or_default();
    format!("{}:{}", dir.display(), real)
}

/// Write the fixture into `dir` and install a `sccache` stub that `cat`s it.
fn write_fixture_stub(dir: &Path) {
    fs::write(dir.join("fixture.json"), FIXTURE).expect("write fixture");
    write_stub(
        dir,
        &format!("#!/bin/sh\ncat \"{}/fixture.json\"\n", dir.display()),
    );
}

/// The cache directory that [`FIXTURE`] names.
const FIXTURE_CACHE: &str = "/Users/example/sccache";

/// A config with one row, which is the count of the evictions.
const EVICTIONS_CONFIG: &str = r#"metrics = [ { key = "cache_evictions", spark = true } ]"#;

/// Makes a cache directory in `dir` that holds two entries, and installs a
/// `sccache` stub that names it. Also writes [`EVICTIONS_CONFIG`], and gives the
/// path of that file.
fn write_local_cache_stub(dir: &Path) -> String {
    let cache = dir.join("cache");
    for entry in ["0/a/0a11", "f/0/1/f012"] {
        let path = cache.join(entry);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the entry directory");
        fs::write(path, "entry").expect("write the entry");
    }
    let reply = FIXTURE.replace(FIXTURE_CACHE, &cache.display().to_string());
    assert_ne!(reply, FIXTURE, "the fixture must name {FIXTURE_CACHE}");
    fs::write(dir.join("fixture.json"), reply).expect("write fixture");
    write_stub(dir, "#!/bin/sh\ncat \"$(dirname \"$0\")/fixture.json\"\n");

    let config = dir.join("evictions.toml");
    fs::write(&config, EVICTIONS_CONFIG).expect("write config");
    config.display().to_string()
}

/// One poll cannot give a count of evictions, also when the cache directory is
/// there. Thus one-shot mode shows no value, and it never shows `0`.
#[test]
fn one_shot_mode_has_no_value_for_cache_evictions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    let config = write_local_cache_stub(dir.path());
    let run = |args: &[&str]| {
        let mut all = vec!["--config", &config];
        all.extend(args);
        let out = run_seescc_iso(&path_with_stub(dir.path()), iso.path(), &all);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("the output is UTF-8")
    };

    for args in [&[][..], &["--one-shot"][..]] {
        let table = run(args);
        assert_eq!(
            table.lines().last(),
            Some(" Cache evictions  -"),
            "{args:?}: {table}"
        );
    }
    assert_eq!(
        run(&["--format", "json"]),
        "{\"cache_evictions\":null}\n",
        "a script must see that no value exists"
    );
}

/// The live view starts a walk of the cache directory after its first frame, and it
/// shows the count when the walk ends. The poll interval is one hour, thus the end of
/// the walk causes the second frame.
#[test]
fn the_live_view_shows_a_count_after_the_first_walk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    let config = write_local_cache_stub(dir.path());

    let terminal = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("the pseudo-terminal opens");
    #[expect(
        clippy::disallowed_methods,
        reason = "portable-pty has no entrance in childenv, so the loop below applies its rule by name"
    )]
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_seescc"));
    for name in childenv::inherited_git_variables(childenv::InheritedGitEnvironment::ShedEverything)
    {
        command.env_remove(name);
    }
    command.args(["--config", &config, "--poll-interval", "1h"]);
    command.env("PATH", path_with_stub(dir.path()));
    command.env("HOME", iso.path());
    command.env("XDG_CONFIG_HOME", iso.path());
    command.env("TERM", "xterm-256color");
    let mut child = terminal
        .slave
        .spawn_command(command)
        .expect("seescc starts on the pseudo-terminal");
    drop(terminal.slave);
    let mut keys = terminal.master.take_writer().expect("a writer");
    let mut reader = terminal.master.try_clone_reader().expect("a reader");
    let (sender, chunks) = channel();
    std::thread::spawn(move || {
        let mut chunk = [0_u8; 4096];
        while let Ok(read @ 1..) = reader.read(&mut chunk) {
            if sender.send(chunk[..read].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut shown = Vec::new();
    let has_count = read_until(&chunks, &mut shown, "Cache evictions  0  ");
    // The write fails if seescc ended already, and the asserts report that.
    let _ = keys.write_all(b"q").and_then(|()| keys.flush());
    // The view leaves the alternate screen when it ends.
    let has_ended = read_until(&chunks, &mut shown, "\u{1b}[?1049l");
    // Each assert comes after the end of the child, thus no failure leaves it.
    if !has_ended {
        let _ = child.kill();
    }
    let status = child.wait().expect("seescc ends");

    let shown = String::from_utf8_lossy(&shown);
    assert!(has_count, "no count: {shown:?}");
    assert!(has_ended, "`q` must end the view: {shown:?}");
    assert!(status.success(), "{status:?}: {shown:?}");
    assert!(
        shown.contains("Cache evictions  -"),
        "the first frame has no count: {shown:?}"
    );
}

/// Adds the output of the terminal to `shown` until it holds `text`. Tells if the text
/// came before the terminal closed and before the time limit.
fn read_until(chunks: &Receiver<Vec<u8>>, shown: &mut Vec<u8>, text: &str) -> bool {
    let deadline = Instant::now() + testwait::EVENT_BOUND;
    while !String::from_utf8_lossy(shown).contains(text) {
        match chunks.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(chunk) => shown.extend(chunk),
            Err(_) => return false,
        }
    }
    true
}

#[test]
fn happy_path_shows_rust_only_metrics() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_fixture_stub(dir.path());

    let out = run_seescc_iso(&path_with_stub(dir.path()), iso.path(), &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "seescc failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Header + the five default metrics with formatted Rust values.
    assert!(
        stdout.contains("sccache · Rust"),
        "missing header: {stdout}"
    );
    assert!(stdout.contains("Compile requests"));
    assert!(stdout.contains("4,786"));
    assert!(stdout.contains("Requests executed"));
    assert!(stdout.contains("3,880"));
    assert!(stdout.contains("Cache hits"));
    assert!(stdout.contains("1,718")); // Rust hits only
    assert!(stdout.contains("Cache misses"));
    assert!(stdout.contains("963")); // Rust misses only
    assert!(stdout.contains("Hit rate"));
    assert!(stdout.contains("64.1%"));

    // Rust-only: C/C++ and Assembler numbers must NOT leak in, and we must not
    // be summing across languages.
    assert!(!stdout.contains("516"), "C/C++ hits leaked: {stdout}");
    assert!(
        !stdout.contains("2,430"),
        "summed across all languages: {stdout}"
    );
    assert!(!stdout.contains("C/C++"));
    assert!(!stdout.contains("Assembler"));
}

#[test]
fn garbled_json_exits_nonzero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_stub(dir.path(), "#!/bin/sh\nprintf 'this is not json'\n");

    let out = run_seescc_iso(&path_with_stub(dir.path()), iso.path(), &[]);
    assert!(!out.status.success(), "expected failure on garbled JSON");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("parse"),
        "stderr should mention parse failure: {stderr}"
    );
}

#[test]
fn sccache_nonzero_exit_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_stub(dir.path(), "#!/bin/sh\necho boom >&2\nexit 2\n");

    let out = run_seescc_iso(&path_with_stub(dir.path()), iso.path(), &[]);
    assert!(
        !out.status.success(),
        "expected failure when sccache exits non-zero"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("failed"),
        "stderr should report the failed poll: {stderr}"
    );
}

#[test]
fn missing_sccache_exits_nonzero_with_clear_error() {
    let empty = tempfile::tempdir().expect("tempdir"); // empty dir, no sccache
    let iso = tempfile::tempdir().expect("iso tempdir");
    let out = run_seescc_iso(&empty.path().display().to_string(), iso.path(), &[]);
    assert!(
        !out.status.success(),
        "expected failure when sccache absent"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("sccache"),
        "stderr should name sccache: {stderr}"
    );
    assert!(
        stderr.contains("not found"),
        "stderr should say not found: {stderr}"
    );
}

/// A custom config (`--config`) must drive the rendered output: an empty
/// `languages` list sums across all languages, and arbitrary global metrics
/// render. Proves the binary honors `--config` rather than the built-in defaults.
#[test]
fn custom_config_changes_output() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_fixture_stub(dir.path());

    let config_path = dir.path().join("custom.toml");
    fs::write(
        &config_path,
        r#"languages = []
metrics = [
  { key = "cache_hits", label = "Cache hits" },
  { key = "cache_writes", label = "Cache writes" },
]
"#,
    )
    .expect("write custom config");

    let out = run_seescc_iso(
        &path_with_stub(dir.path()),
        iso.path(),
        &["--config", &config_path.display().to_string()],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "seescc --config failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Empty `languages` ⇒ summed across all languages: 196 + 1718 + 516 = 2430.
    assert!(
        stdout.contains("2,430"),
        "all-language cache_hits (2,430) must appear: {stdout}"
    );
    // Must NOT be the Rust-only value.
    assert!(
        !stdout.contains("1,718"),
        "Rust-only cache_hits (1,718) leaked — languages = [] was ignored: {stdout}"
    );
    // An arbitrary global metric must render.
    assert!(
        stdout.contains("Cache writes"),
        "the configured Cache writes row must render: {stdout}"
    );
    assert!(
        stdout.contains("1,373"),
        "cache_writes value (1,373) must render: {stdout}"
    );
    // Empty languages ⇒ the header label reads "all".
    assert!(
        stdout.contains("sccache · all"),
        "empty languages must produce the `all` header label: {stdout}"
    );
}

/// `--write-default-config` must write the annotated defaults to the target
/// path (creating missing parents), refuse to clobber without `--force`, and
/// overwrite with `--force`. It must not require an sccache on PATH.
#[test]
fn write_default_config_roundtrip() {
    let iso = tempfile::tempdir().expect("iso tempdir");
    // A nested path whose parents do not yet exist.
    let target = iso.path().join("sub").join("config.toml");
    let target_arg = target.display().to_string();
    assert!(!target.exists(), "precondition: target must not exist");

    // No sccache stub on PATH: the write path must run before the which() check.
    let bare_path = iso.path().display().to_string();

    let first = run_seescc_iso(
        &bare_path,
        iso.path(),
        &["--write-default-config", "--config", &target_arg],
    );
    assert!(
        first.status.success(),
        "first --write-default-config must succeed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(target.exists(), "the config file must exist after writing");
    let written = fs::read_to_string(&target).expect("read back written config");
    assert!(
        written.contains(r#"languages = ["Rust"]"#),
        "written config must contain the default languages line: {written}"
    );
    assert!(
        written.contains(r#"# { key = "cache_evictions""#),
        "the written config must name the row that is off by default: {written}"
    );

    // Without --force, a second write must refuse and say so.
    let second = run_seescc_iso(
        &bare_path,
        iso.path(),
        &["--write-default-config", "--config", &target_arg],
    );
    assert!(
        !second.status.success(),
        "second --write-default-config without --force must fail"
    );
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("already exists"),
        "stderr must mention the file already exists: {stderr}"
    );

    // With --force, the overwrite must succeed.
    let forced = run_seescc_iso(
        &bare_path,
        iso.path(),
        &["--write-default-config", "--force", "--config", &target_arg],
    );
    assert!(
        forced.status.success(),
        "--write-default-config --force must overwrite: {}",
        String::from_utf8_lossy(&forced.stderr)
    );
}

/// Under a watch-like wrapper (stdout captured, `COLUMNS` exported) the one-shot
/// frame must lay out at the wrapper's width — minus the one-cell safety margin —
/// not the 80-column fallback. With `COLUMNS=120` the header right-justifies the
/// clock against 119 columns, so the header line is 119 columns wide. This is the
/// gsw-parity fix: colors are already forced on via the same `COLUMNS` signal, so
/// the width must follow it too instead of stranding the clock at column 80.
#[test]
fn one_shot_width_honors_columns_under_a_wrapper() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_fixture_stub(dir.path());

    let out = run_seescc_iso_columns(&path_with_stub(dir.path()), iso.path(), 120, &[]);
    assert!(
        out.status.success(),
        "seescc failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert_eq!(
        header_width(&stdout),
        119,
        "COLUMNS=120 must lay the one-shot header out at 120-1=119 columns, \
         not the 80-column fallback; stdout:\n{stdout}"
    );
}

/// Without any `COLUMNS` signal (a plain pipe) the one-shot frame falls back to
/// the shared 80-column default, minus the same one-cell margin, so the header is
/// 79 columns wide. This pins the margin/fallback consolidation: the one-shot and
/// watch paths now subtract the margin in exactly one place, so a plain pipe lands
/// at 79, never the bare 80.
#[test]
fn one_shot_width_falls_back_to_eighty_minus_margin_without_columns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    write_fixture_stub(dir.path());

    // `run_seescc_iso` removes COLUMNS, so no width signal reaches the child even
    // if the test runner leaked one.
    let out = run_seescc_iso(&path_with_stub(dir.path()), iso.path(), &[]);
    assert!(
        out.status.success(),
        "seescc failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert_eq!(
        header_width(&stdout),
        79,
        "with no COLUMNS the one-shot header must fall back to 80-1=79 columns; \
         stdout:\n{stdout}"
    );
}

/// A redirected standard input ends the live view with a message and the status 1.
///
/// The test is for macOS only. There `crossterm` opens `/dev/tty`, and the
/// system cannot poll that file, thus the reader of the keys cannot start. Linux
/// can poll `/dev/tty`, thus the view continues there.
#[cfg(target_os = "macos")]
#[test]
fn a_redirected_standard_input_ends_the_live_view_with_a_message() {
    let dir = tempfile::tempdir().expect("tempdir");
    let iso = tempfile::tempdir().expect("iso tempdir");
    let config = write_local_cache_stub(dir.path());
    let mut command = base_command(
        &path_with_stub(dir.path()),
        iso.path(),
        &["--config", &config, "--poll-interval", "1h"],
    );
    command
        .env("TERM", "xterm-256color")
        .env_remove("COLUMNS")
        .env_remove("LINES");

    // The helper gives a null standard input, a controlling terminal, and both
    // output streams on that terminal.
    let output =
        gitscratch::testing::pty::Pty::open(100).run_within(testwait::EVENT_BOUND, command);

    let shown = testcolor::strip_ansi(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(output.status.code(), Some(1), "{shown:?}");
    assert!(
        shown.contains("no redirect of its standard input"),
        "{shown:?}"
    );
}
