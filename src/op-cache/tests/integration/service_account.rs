//! End-to-end tests of the 1Password service account token. Each test runs the
//! real `op-cache` binary with a fake `op` that records its environment.

use crate::support::{audit_text, records, unique_token, Fixture, OP_MUST_NOT_RUN, REFERENCE};
use gitscratch::testing::{child_ran, run_child_half};
use shellquote::shell_quote;
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Tells a test that it runs as the child half of itself.
const CHILD_MARKER: &str = "OP_CACHE_TEST_CHILD";

/// A value that must stay in the shell of the person who runs the tests.
const DECOY: &str = "decoy-of-the-shell";

/// The mode of a token file that op-cache accepts.
const PRIVATE_MODE: u32 = 0o600;

/// A mode that op-cache refuses.
const OPEN_MODE: u32 = 0o644;

/// The one `OP_` variable that the fixture sets.
const NOTIFY_OFF: &str = "OP_CACHE_NOTIFY=0";

/// The variables that win over the token file.
const PRIORITY_VARIABLES: [&str; 3] = [
    "OP_SERVICE_ACCOUNT_TOKEN",
    "OP_CONNECT_HOST",
    "OP_CONNECT_TOKEN",
];

/// The pause between two looks at a child that runs.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// One way to make op-cache run `op`.
struct Request {
    /// The arguments of `op-cache`.
    args: &'static [&'static str],
    /// The body of a fake `op` that gives the value of this request.
    answer: &'static str,
}

/// One request for each operation of `op`.
const REQUESTS: [Request; 3] = [
    Request {
        args: &["read", REFERENCE],
        answer: "echo value",
    },
    Request {
        args: &["read-binary", "op://Private/Item/file.png", "out/file.png"],
        answer: "printf value > \"$3\"",
    },
    Request {
        args: &["list-fields", "op://Private/Item"],
        answer: r#"echo '{"title":"Item","fields":[{"label":"credential","value":"value"}]}'"#,
    },
];

/// A token with the prefix of a service account token, which no other test
/// shares.
fn service_account_token(label: &str) -> String {
    format!("ops_{}", unique_token(label))
}

/// Installs a fake `op` that appends its environment and its arguments to two
/// files, and then runs `body`.
fn install_recording_op(fixture: &Fixture, body: &str) {
    let environment = shell_quote(&fixture.path("op-environment").to_string_lossy());
    let arguments = shell_quote(&fixture.path("op-arguments").to_string_lossy());
    fixture.install_fake_op(&format!(
        "env >> {environment}\nprintf '%s\\n' \"$@\" >> {arguments}\n{body}"
    ));
}

/// The text of the file `name` of the fixture, which a child of op-cache wrote.
fn recorded(fixture: &Fixture, name: &str) -> String {
    fs::read_to_string(fixture.path(name))
        .unwrap_or_else(|error| panic!("no child wrote {name}: {error}"))
}

/// The environment of each run of the recording `op`, one variable on a line.
fn op_environment(fixture: &Fixture) -> String {
    recorded(fixture, "op-environment")
}

/// The fixture must hide the 1Password settings of the shell, or a test reads
/// the real token of the person who runs it. The parent half states the decoys,
/// because a test cannot change the environment of its own process.
#[test]
fn the_fixture_hides_the_1password_settings_of_the_shell() {
    if std::env::var_os(CHILD_MARKER).is_some() {
        let fixture = Fixture::new();
        install_recording_op(&fixture, "echo value");

        let output = fixture.read(REFERENCE);

        assert!(
            output.status.success(),
            "op-cache failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let environment = op_environment(&fixture);
        assert!(
            !environment.contains(DECOY),
            "a setting of the shell reached op: {environment}"
        );
        child_ran();
        return;
    }
    let outcome = run_child_half(
        "service_account::the_fixture_hides_the_1password_settings_of_the_shell",
        |child| {
            child
                .env(CHILD_MARKER, "1")
                .env("OP_SERVICE_ACCOUNT_TOKEN", DECOY)
                .env("OP_CONNECT_HOST", DECOY)
                .env("XDG_CONFIG_HOME", format!("/{DECOY}"));
        },
    );
    if let Err(report) = outcome {
        panic!("{report}");
    }
}

/// The value of the variable `name` in `environment`, which holds one variable
/// on each line.
fn variable<'a>(environment: &'a str, name: &str) -> Option<&'a str> {
    environment
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

/// The variables of `environment` that start with `OP_`, in order. The fixture
/// always sets [`NOTIFY_OFF`].
fn op_settings(environment: &str) -> Vec<&str> {
    let mut settings: Vec<&str> = environment
        .lines()
        .filter(|line| line.starts_with("OP_"))
        .collect();
    settings.sort_unstable();
    settings
}

#[test]
fn each_operation_gives_op_the_trimmed_token_of_the_file() {
    for Request { args, answer } in REQUESTS {
        let fixture = Fixture::new();
        let token = service_account_token("file");
        fixture.write_token_file(format!(" \n{token}\n\n"), PRIVATE_MODE);
        install_recording_op(&fixture, answer);

        let output = fixture.command().args(args).output().expect("run op-cache");

        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let environment = op_environment(&fixture);
        assert_eq!(
            variable(&environment, "OP_SERVICE_ACCOUNT_TOKEN"),
            Some(token.as_str()),
            "{args:?} gave op a different token"
        );
        assert_eq!(
            variable(&environment, "OP_BIOMETRIC_UNLOCK_ENABLED"),
            Some("false"),
            "{args:?} let op use the desktop app"
        );
    }
}

/// Gives `command` the value `configured` as `XDG_CONFIG_HOME`. `None` removes
/// the variable.
fn set_config_home(command: &mut Command, configured: Option<impl AsRef<OsStr>>) {
    match configured {
        Some(value) => command.env("XDG_CONFIG_HOME", value),
        None => command.env_remove("XDG_CONFIG_HOME"),
    };
}

/// The rule of the audit trail: only an absolute `XDG_CONFIG_HOME` counts.
#[test]
fn the_token_file_is_below_home_without_a_usable_xdg_config_home() {
    for configured in [None, Some(""), Some("relative")] {
        let fixture = Fixture::new();
        let token = service_account_token("home");
        fixture.write_token_file(&token, PRIVATE_MODE);
        fs::rename(fixture.path("config"), fixture.path("home").join(".config"))
            .expect("move the configuration below the home directory");
        install_recording_op(&fixture, "echo value");

        let mut command = fixture.command();
        set_config_home(&mut command, configured);
        let output = command
            .args(["read", REFERENCE])
            .output()
            .expect("run op-cache");

        assert!(
            output.status.success(),
            "XDG_CONFIG_HOME={configured:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            variable(&op_environment(&fixture), "OP_SERVICE_ACCOUNT_TOKEN"),
            Some(token.as_str()),
            "XDG_CONFIG_HOME={configured:?} hid the token file below HOME"
        );
    }
}

/// The text of the one fenced code block of the README that writes the token
/// file. Panics when no block, or more than one block, matches.
fn readme_command() -> String {
    let blocks: Vec<&str> = include_str!("../../README.md")
        .split("```")
        .skip(1)
        .step_by(2)
        .filter(|block| block.contains("service-account-token") && block.contains("cat >"))
        .collect();
    let [block] = blocks[..] else {
        panic!(
            "the README must have one code block that writes the token file, but it has {}",
            blocks.len()
        );
    };
    block.strip_prefix("sh").unwrap_or(block).to_owned()
}

/// Runs `script` in `sh` as a person runs a command that writes the token file,
/// and gives it `token` on its standard input. The option `-C` sets
/// `noclobber`, which some people set in their shell.
fn run_token_command(
    fixture: &Fixture,
    script: &str,
    configured: Option<&OsStr>,
    token: &str,
) -> ExitStatus {
    let mut shell = childenv::fixture_command("sh");
    shell
        .args(["-C", "-c", script])
        .env("HOME", fixture.path("home"))
        .current_dir(fixture.path("repo"))
        .stdin(Stdio::piped());
    set_config_home(&mut shell, configured);
    let mut child = shell.spawn().expect("start sh");
    let written = child
        .stdin
        .take()
        .expect("sh has a standard input")
        .write_all(format!("{token}\n").as_bytes());
    // A shell that refuses the redirection can end before it reads the token.
    // The caller then judges the exit status.
    if let Err(error) = written {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe, "give sh the token");
    }
    child.wait().expect("wait for sh")
}

/// Reads a secret, and expects that `op` gets `token` from the token file.
fn assert_op_gets(fixture: &Fixture, configured: Option<&OsStr>, token: &str, case: &str) {
    let mut command = fixture.command();
    set_config_home(&mut command, configured);
    let output = command
        .args(["read", REFERENCE])
        .output()
        .expect("run op-cache");

    assert!(
        output.status.success(),
        "{case}: op-cache failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        variable(&op_environment(fixture), "OP_SERVICE_ACCOUNT_TOKEN"),
        Some(token),
        "{case}: op-cache did not read the file that the command wrote"
    );
}

/// A person runs the command of the README in a shell that can have its own
/// `XDG_CONFIG_HOME`. op-cache must read the file that the command writes.
#[test]
fn the_command_of_the_readme_writes_the_token_file_that_op_cache_reads() {
    let script = readme_command();
    for case in ["absolute", "unset", "empty", "relative"] {
        let fixture = Fixture::new();
        let configured = match case {
            "absolute" => Some(fixture.path("config").into_os_string()),
            "unset" => None,
            "empty" => Some("".into()),
            _ => Some("relative".into()),
        };
        let configured = configured.as_deref();
        let token = service_account_token("readme");
        install_recording_op(&fixture, "echo value");

        let status = run_token_command(&fixture, &script, configured, &token);
        assert!(status.success(), "{case}: the command of the README failed");

        assert_op_gets(&fixture, configured, &token, case);
    }
}

#[test]
fn the_command_of_the_readme_replaces_a_token_file_that_others_can_read() {
    let fixture = Fixture::new();
    fixture.write_token_file(service_account_token("old"), OPEN_MODE);
    install_recording_op(&fixture, "echo value");
    let configured = fixture.path("config").into_os_string();
    let token = service_account_token("new");

    let status = run_token_command(&fixture, &readme_command(), Some(&configured), &token);

    assert!(status.success(), "the command of the README failed");
    assert_op_gets(&fixture, Some(&configured), &token, "a file of mode 0644");
}

#[test]
fn the_repair_of_a_refusal_replaces_the_token_file() {
    let fixture = Fixture::new();
    fixture.write_token_file("", PRIVATE_MODE);
    let message = refusal(&fixture, "an empty file");
    let Some((script, _)) = message
        .split_once("run ")
        .and_then(|(_, rest)| rest.split_once(", paste the token"))
    else {
        panic!("the message has no command: {message}");
    };
    let configured = fixture.path("config").into_os_string();
    let token = service_account_token("repair");

    let status = run_token_command(&fixture, script, Some(&configured), &token);

    assert!(status.success(), "the command of the message failed");
    assert_op_gets(&fixture, Some(&configured), &token, "the repair");
}

/// The output of `command`. A command that hangs is stopped, and the test
/// fails.
fn bounded_output(mut command: Command) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start op-cache");
    let deadline = Instant::now() + testwait::EVENT_BOUND;
    while child.try_wait().expect("look at op-cache").is_none() {
        if Instant::now() > deadline {
            child.kill().expect("stop op-cache");
            child.wait().expect("reap op-cache");
            panic!("op-cache hangs");
        }
        thread::sleep(POLL_INTERVAL);
    }
    child.wait_with_output().expect("read the output")
}

/// Reads a secret, and expects that op-cache refuses the token file before it
/// starts `op`. Returns the message, which names the token file.
fn refusal(fixture: &Fixture, case: &str) -> String {
    install_recording_op(fixture, "echo value");
    let mut command = fixture.command();
    command.args(["read", REFERENCE]);

    let output = bounded_output(command);

    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{case}: the read passed");
    assert!(output.stdout.is_empty(), "{case}: something is on stdout");
    assert!(
        !fixture.path("op-environment").exists(),
        "{case}: op ran: {message}"
    );
    assert!(
        !fixture.audit_file().exists(),
        "{case}: the audit trail has a run of op: {message}"
    );
    assert_eq!(message.lines().count(), 1, "{case}: a retry ran: {message}");
    assert!(
        message.contains(&*fixture.token_file().to_string_lossy()),
        "{case}: the message has no path: {message}"
    );
    message
}

#[test]
fn a_token_file_that_the_group_or_others_can_use_is_refused() {
    for mode in [0o601, 0o602, 0o604, 0o610, 0o620, 0o640, 0o644] {
        let case = format!("mode {mode:04o}");
        let fixture = Fixture::new();
        let token = service_account_token("open");
        fixture.write_token_file(&token, mode);

        let message = refusal(&fixture, &case);

        let repair = format!(
            "chmod 600 {}",
            shell_quote(&fixture.token_file().to_string_lossy())
        );
        assert!(
            message.contains(&repair),
            "{case}: no command that repairs the mode: {message}"
        );
        assert!(
            message.contains(&format!("{mode:04o}")),
            "{case}: {message}"
        );
        assert!(
            !message.contains(&token),
            "{case}: the message shows the token: {message}"
        );
    }
}

#[test]
fn a_token_file_that_holds_no_token_is_refused() {
    let secret = unique_token("content");
    let not_utf_8 = [b"ops_", secret.as_bytes(), b"\xff"].concat();
    let not_one_token = "holds white space or a control character";
    let cases: [(&str, Vec<u8>, &str); 9] = [
        ("an empty file", Vec::new(), "is empty"),
        ("only blank space", b" \n\t\n".to_vec(), "is empty"),
        ("not UTF-8", not_utf_8, "is not UTF-8"),
        (
            "a different secret",
            secret.clone().into_bytes(),
            "does not start with \"ops_\"",
        ),
        (
            "the prefix after other text",
            format!("token: ops_{secret}").into_bytes(),
            "does not start with \"ops_\"",
        ),
        (
            "a token on two lines",
            format!("ops_{secret}\nmore").into_bytes(),
            not_one_token,
        ),
        (
            "a space in the token",
            format!("ops_{secret} more").into_bytes(),
            not_one_token,
        ),
        (
            "two tokens",
            format!("ops_{secret}\nops_{secret}\n").into_bytes(),
            not_one_token,
        ),
        (
            "a NUL byte",
            format!("ops_{secret}\0more").into_bytes(),
            not_one_token,
        ),
    ];
    for (case, content, fault) in cases {
        let fixture = Fixture::new();
        fixture.write_token_file(content, PRIVATE_MODE);

        let message = refusal(&fixture, case);

        assert!(
            message.contains(fault),
            "{case}: the message has no cause: {message}"
        );
        assert!(
            message.contains("write the token to the file again"),
            "{case}: the message has no next step: {message}"
        );
        assert!(
            !message.contains(&secret),
            "{case}: the message shows the content: {message}"
        );
    }
}

/// Puts a thing at the path of the token file.
type MakeThing = fn(&Path);

/// Makes a FIFO at `path`. No process writes to it.
fn make_fifo(path: &Path) {
    let status = childenv::fixture_command("mkfifo")
        .args(["-m", "600"])
        .arg(path)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
}

/// A thing at the path that is not a readable regular file must not look like
/// "no file", because op-cache then asks the desktop app of a host that has no
/// person. No case uses the mode of a file, because root can read each file.
#[test]
fn a_token_file_that_op_cache_cannot_read_is_refused() {
    let cases: [(&str, MakeThing, &str); 4] = [
        (
            "a directory",
            |path| fs::create_dir(path).expect("create the directory"),
            "it is not a regular file",
        ),
        ("a FIFO", make_fifo, "it is not a regular file"),
        (
            "a link to itself",
            |path| symlink(path, path).expect("create the link"),
            "(os error ",
        ),
        (
            "a link to a missing file",
            |path| symlink(path.with_extension("gone"), path).expect("create the link"),
            "(os error ",
        ),
    ];
    for (case, make, cause) in cases {
        let fixture = Fixture::new();
        let file = fixture.token_file();
        fs::create_dir_all(file.parent().expect("the token file has a directory"))
            .expect("create the token directory");
        make(&file);

        let message = refusal(&fixture, case);

        assert!(
            message.contains(cause),
            "{case}: the message has no cause: {message}"
        );
        assert!(
            message.contains("correct the file or remove it"),
            "{case}: the message has no next step: {message}"
        );
    }
}

/// The file has a mode that op-cache refuses, thus a read of it fails the test.
#[test]
fn a_1password_variable_wins_and_op_gets_the_environment_unchanged() {
    for name in PRIORITY_VARIABLES {
        let fixture = Fixture::new();
        fixture.write_token_file(service_account_token("ignored"), OPEN_MODE);
        install_recording_op(&fixture, "echo value");

        let output = fixture
            .command()
            .args(["read", REFERENCE])
            .env(name, "from-the-shell")
            .output()
            .expect("run op-cache");

        assert!(
            output.status.success(),
            "op-cache read the token file with {name} set: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            op_settings(&op_environment(&fixture)),
            [NOTIFY_OFF, &format!("{name}=from-the-shell")],
            "{name} is set, thus op must get the environment unchanged"
        );
    }
}

/// An empty variable is not a choice. But op 2.44.0 uses 1Password Connect also
/// when the two Connect variables are empty, and it then ignores the token.
/// Thus they must not reach `op` together with the token of the file.
#[test]
fn an_empty_1password_variable_does_not_hide_the_token_file() {
    let fixture = Fixture::new();
    let token = service_account_token("empty-variables");
    fixture.write_token_file(&token, PRIVATE_MODE);
    install_recording_op(&fixture, "echo value");

    let output = fixture
        .command()
        .args(["read", REFERENCE])
        .envs(PRIORITY_VARIABLES.map(|name| (name, "")))
        .output()
        .expect("run op-cache");

    assert!(
        output.status.success(),
        "op-cache failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        op_settings(&op_environment(&fixture)),
        [
            "OP_BIOMETRIC_UNLOCK_ENABLED=false",
            NOTIFY_OFF,
            &format!("OP_SERVICE_ACCOUNT_TOKEN={token}"),
        ]
    );
}

/// `HOME=/dev/null` is usual for a daemon. No file can be below it, thus that
/// is "no file" too, and not a file that op-cache cannot read.
#[test]
fn without_a_token_file_op_gets_no_new_variable() {
    for home in [None, Some("/dev/null")] {
        let fixture = Fixture::new();
        install_recording_op(&fixture, "echo value");
        let mut command = fixture.command();
        if let Some(home) = home {
            command.env_remove("XDG_CONFIG_HOME").env("HOME", home);
        }

        let output = command
            .args(["read", REFERENCE])
            .output()
            .expect("run op-cache");

        assert!(
            output.status.success(),
            "HOME={home:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            op_settings(&op_environment(&fixture)),
            [NOTIFY_OFF],
            "HOME={home:?} changed the environment of op"
        );
    }
}

#[test]
fn a_cache_hit_does_not_read_the_token_file() {
    for Request { args, answer } in REQUESTS {
        let fixture = Fixture::new();
        fixture.install_fake_op(answer);
        let first = fixture.command().args(args).output().expect("run op-cache");
        assert!(
            first.status.success(),
            "the first run of {args:?} failed: {}",
            String::from_utf8_lossy(&first.stderr)
        );
        fixture.install_fake_op(OP_MUST_NOT_RUN);
        fixture.write_token_file(service_account_token("ignored"), OPEN_MODE);

        let cache_hit = fixture.command().args(args).output().expect("run op-cache");

        assert!(
            cache_hit.status.success(),
            "a cache hit of {args:?} read the token file: {}",
            String::from_utf8_lossy(&cache_hit.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&cache_hit.stdout),
            String::from_utf8_lossy(&first.stdout),
            "a cache hit of {args:?} gave a different output"
        );
    }
}

#[test]
fn an_override_does_not_read_the_token_file() {
    let fixture = Fixture::new();
    fixture.install_fake_op(OP_MUST_NOT_RUN);
    fixture.write_token_file(service_account_token("ignored"), OPEN_MODE);
    let override_variable = unique_token("ENVVAR").replace('-', "_");

    let output = fixture
        .command()
        .args(["read", "op://Private/Item/other"])
        .args(["--env-var", &override_variable])
        .env(&override_variable, "from-env")
        .output()
        .expect("run op-cache");

    assert!(
        output.status.success(),
        "an override read the token file: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "from-env");
}

/// The fake `op` removes the file on its first run, thus a second read of the
/// file gives the later attempts no token.
#[test]
fn op_cache_reads_the_token_file_one_time_for_all_attempts() {
    let fixture = Fixture::new();
    let token = service_account_token("one-read");
    fixture.write_token_file(&token, PRIVATE_MODE);
    let file = shell_quote(&fixture.token_file().to_string_lossy());
    install_recording_op(&fixture, &format!("rm -f {file}\nexit 1"));

    let output = fixture.read(REFERENCE);

    assert!(!output.status.success(), "op failed, but the read passed");
    let environment = op_environment(&fixture);
    let attempts = environment
        .lines()
        .filter(|line| *line == format!("OP_SERVICE_ACCOUNT_TOKEN={token}"))
        .count();
    assert_eq!(attempts, 3, "each attempt gets the token: {environment}");
}

/// The last line of the standard error of `output`, which is the error.
fn error_line(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
}

/// What `op` says when the service account cannot read the vault.
const OP_REFUSAL: &str = "isn't a vault in this account";

/// The threads run the operations at the same time, because each one waits
/// between its attempts.
#[test]
fn an_op_that_gives_no_value_for_the_token_of_the_file_names_the_file() {
    thread::scope(|scope| {
        for Request { args, .. } in REQUESTS {
            scope.spawn(move || {
                let fixture = Fixture::new();
                fixture.write_token_file(service_account_token("refused"), PRIVATE_MODE);
                fixture.install_fake_op(&format!("echo \"{OP_REFUSAL}\" >&2\nexit 1"));

                let output = fixture.command().args(args).output().expect("run op-cache");

                assert!(!output.status.success(), "{args:?} passed");
                let said: Vec<_> = records(&audit_text(&fixture))
                    .iter()
                    .filter_map(|record| record.get("op_stderr").cloned())
                    .collect();
                assert_eq!(said, [OP_REFUSAL; 3], "{args:?}: the text of op");
                let error = error_line(&output);
                for part in [
                    args[1],
                    "after 3 attempts",
                    &fixture.token_file().to_string_lossy(),
                    "make sure that the service account can read the vault",
                    "A service account can never read the Private vault",
                ] {
                    assert!(error.contains(part), "{args:?}: no {part:?} in {error}");
                }
            });
        }
    });
}

/// A token file that op-cache did not use is not the cause of the failure.
#[test]
fn an_op_that_gives_no_value_without_the_token_of_the_file_names_no_file() {
    let fixture = Fixture::new();
    fixture.write_token_file(service_account_token("ignored"), PRIVATE_MODE);
    fixture.install_fake_op("exit 1");

    let output = fixture
        .command()
        .args(["read", REFERENCE])
        .env("OP_SERVICE_ACCOUNT_TOKEN", "from-the-shell")
        .output()
        .expect("run op-cache");

    assert_eq!(
        error_line(&output),
        format!("error: failed to read \"{REFERENCE}\" from 1Password after 3 attempts")
    );
}

/// Looks for the token in each place that must not hold it, after a read that
/// `op` answers and after a read that `op` refuses.
#[test]
fn only_op_gets_the_token_of_the_file() {
    thread::scope(|scope| {
        for Request { args, answer } in REQUESTS {
            for body in [answer, "echo 'op failed' >&2\nexit 1"] {
                scope.spawn(move || {
                    let fixture = Fixture::new();
                    let token = service_account_token("only-op");
                    fixture.write_token_file(&token, PRIVATE_MODE);
                    install_recording_op(&fixture, body);
                    let git = shell_quote(&fixture.path("git-environment").to_string_lossy());
                    fixture
                        .install_script("git", &format!("env >> {git}\nexec /usr/bin/git \"$@\""));

                    let output = fixture.command().args(args).output().expect("run op-cache");

                    let answered = body == answer;
                    assert_eq!(output.status.success(), answered, "{args:?} {body:?}");
                    assert!(
                        op_environment(&fixture).contains(&token),
                        "{args:?}: op has no token, thus this test proves nothing"
                    );
                    let mut places = vec![
                        ("the arguments of op", recorded(&fixture, "op-arguments")),
                        (
                            "the environment of git",
                            recorded(&fixture, "git-environment"),
                        ),
                        ("the audit trail", audit_text(&fixture)),
                        (
                            "stdout",
                            String::from_utf8_lossy(&output.stdout).into_owned(),
                        ),
                        (
                            "stderr",
                            String::from_utf8_lossy(&output.stderr).into_owned(),
                        ),
                    ];
                    if answered {
                        places.push(("the cache file", recorded(&fixture, "repo/.op-cache.json")));
                    }
                    for (place, text) in places {
                        assert!(
                            !text.contains(&token),
                            "{args:?} {body:?}: the token is in {place}: {text}"
                        );
                    }
                });
            }
        }
    });
}

/// One way for `op` to give no value to a listing of labels.
#[derive(Clone, Copy)]
enum RefusingOp {
    /// `op` starts, and it gives no value.
    Fails,
    /// `op` cannot start.
    CannotStart,
}

/// `field_labels` is a library function, and it reads the environment of its
/// own process. Thus the child half calls it, and the parent half states that
/// environment.
#[test]
fn a_listing_of_labels_that_op_refuses_names_the_token_file() {
    if let Some(token_file) = std::env::var_os(CHILD_MARKER) {
        let item = op_cache::OpItem::new("Private", "Item").expect("a correct item");
        match op_cache::field_labels(&item) {
            Err(op_cache::Error::OpReadFailedWithTokenFile {
                reference,
                token_file: named,
            }) => {
                assert_eq!(reference, item.to_string());
                assert_eq!(named, Path::new(&token_file));
            }
            other => panic!("the error does not name the token file: {other:?}"),
        }
        child_ran();
        return;
    }
    thread::scope(|scope| {
        for op in [RefusingOp::Fails, RefusingOp::CannotStart] {
            scope.spawn(move || {
                let fixture = Fixture::new();
                fixture.write_token_file(service_account_token("labels"), PRIVATE_MODE);
                match op {
                    RefusingOp::Fails => fixture.install_fake_op("exit 1"),
                    RefusingOp::CannotStart => fixture.install_unstartable_op(),
                }
                let outcome = run_child_half(
                    "service_account::a_listing_of_labels_that_op_refuses_names_the_token_file",
                    |child| {
                        fixture.isolate(child);
                        if matches!(op, RefusingOp::CannotStart) {
                            // This PATH has one entry, thus it holds no real `op`.
                            child.env("PATH", fixture.path("bin"));
                        }
                        child.env(CHILD_MARKER, fixture.token_file());
                    },
                );
                if let Err(report) = outcome {
                    panic!("{report}");
                }
            });
        }
    });
}
