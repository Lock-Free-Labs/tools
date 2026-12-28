//! A fake `op`, a fake `docker`, and private directories for the end-to-end
//! tests of `vpn-tunnel`.
//!
//! Each fake is first on `PATH`, thus no test reaches a real 1Password account
//! or a real Docker daemon. `vpn-tunnel` starts with an empty environment, thus
//! no `GIT_*`, `DOCKER_*`, `XDG_*`, or `WIREGUARD_*` variable of the person who
//! runs the tests can change what it does.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gitscratch::testing::executable::write_executable;

/// The text that each fake puts in place of the fixture directory.
const DIRECTORY_MARK: &str = "__FIXTURE_DIRECTORY__";

/// The first credential of [`ITEM`].
pub const KEY_1: &str = "fake-wireguard-key-1=";

/// The second credential of [`ITEM`].
pub const KEY_2: &str = "fake-wireguard-key-2=";

/// The 1Password item that `vpn-tunnel` reads when no `--op-path` names one.
pub const ITEM: &str = "op://Private/ProtonVPN WireGuard key";

/// The separator between the parts of one line of the call log. It ends each
/// part, thus an empty argument stays an empty argument.
const SEPARATOR: char = '\u{1f}';

/// The fake `op`. It answers `op item get --vault <vault> --format json --
/// <item>` from the file `op/<vault>/<item>.json`, and it refuses each other
/// call. It writes one line for each call to `op-calls.log`.
const FAKE_OP: &str = r#"#!/bin/sh
# A fake op for the end-to-end tests of vpn-tunnel.
PATH=/usr/bin:/bin
dir=__FIXTURE_DIRECTORY__
echo "$*" >> "$dir/op-calls.log"
if [ "$1 $2 $3 $5 $6 $7" != "item get --vault --format json --" ]; then
    echo "fake op: unexpected call: $*" >&2
    exit 97
fi
if [ ! -f "$dir/op/$4/$8.json" ]; then
    echo "[ERROR] \"$8\" isn't an item in the \"$4\" vault." >&2
    exit 1
fi
cat "$dir/op/$4/$8.json"
"#;

/// The fake `docker`. It writes one line for each call to `docker-calls.log`:
/// the working directory, the key in its environment, and the arguments. The
/// key is `set:<key>`, or `unset` when the environment has no such variable.
///
/// The file `running/<name>` is a container that runs, and its text is the
/// WireGuard key of that container. `compose up` writes such a file with the
/// name and the key that compose itself uses: the name comes from the compose
/// file, and the key comes from the environment, else from `.env`. `compose
/// down` removes the file. `ps`, `inspect`, and `exec` answer from the files.
///
/// The file `docker-down` makes `docker ps` fail with the text of the file.
///
/// A call that is not in the list stops with exit status 97.
const FAKE_DOCKER: &str = r#"#!/bin/sh
# A fake docker for the end-to-end tests of vpn-tunnel.
PATH=/usr/bin:/bin
dir=__FIXTURE_DIRECTORY__
separator=$(printf '\037')
if [ "${WIREGUARD_PRIVATE_KEY+set}" = set ]; then
    key="set:$WIREGUARD_PRIVATE_KEY"
else
    key=unset
fi
line="$(pwd -P)$separator$key$separator"
for argument in "$@"; do
    line="$line$argument$separator"
done
printf '%s\n' "$line" >> "$dir/docker-calls.log"

unexpected() {
    echo "fake docker: unexpected call: $*" >&2
    exit 97
}
# The name of the container that the compose file of this directory pins.
own_name() {
    sed -n 's/^ *container_name: //p' docker-compose.yml
}

case "$1 $2" in
"compose up")
    if [ "$key" = unset ]; then
        value=$(sed -n 's/^WIREGUARD_PRIVATE_KEY=//p' .env)
    else
        value=$WIREGUARD_PRIVATE_KEY
    fi
    printf '%s' "$value" > "$dir/running/$(own_name)"
    ;;
"compose down")
    rm -f "$dir/running/$(own_name)"
    ;;
"compose ps")
    if [ -f "$dir/running/$(own_name)" ]; then
        own_name
    fi
    ;;
"compose logs")
    echo "the logs of $(own_name)"
    ;;
"ps -q")
    if [ -f "$dir/docker-down" ]; then
        cat "$dir/docker-down" >&2
        exit 1
    fi
    ls "$dir/running"
    ;;
"inspect --format")
    format=$3
    shift 3
    for name in "$@"; do
        if [ ! -f "$dir/running/$name" ]; then
            echo "error: no such object: $name" >&2
            exit 1
        fi
        case "$format" in
        *.Config.Env*)
            printf '"/%s"\t["PATH=/usr/bin","WIREGUARD_PRIVATE_KEY=%s"]\n' \
                "$name" "$(cat "$dir/running/$name")"
            ;;
        *.State.Health.Status*)
            echo healthy
            ;;
        *)
            unexpected "inspect --format $format"
            ;;
        esac
    done
    ;;
"exec "*)
    if [ ! -f "$dir/running/$2" ]; then
        echo "Error response from daemon: No such container: $2" >&2
        exit 1
    fi
    echo 203.0.113.7
    ;;
*)
    unexpected "$@"
    ;;
esac
"#;

/// One call that the fake `docker` got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCall {
    /// The working directory of the call.
    pub cwd: PathBuf,
    /// The value of `WIREGUARD_PRIVATE_KEY` in the environment of the call.
    pub key: Option<String>,
    /// The arguments of the call.
    pub args: Vec<String>,
}

/// The result of one run of `vpn-tunnel` or of a generated script.
#[derive(Debug)]
pub struct Run {
    /// The exit status, or `None` when a signal stopped the process.
    pub code: Option<i32>,
    /// What the process wrote to stdout, without ANSI codes.
    pub stdout: String,
    /// What the process wrote to stderr, without ANSI codes.
    pub stderr: String,
}

impl Run {
    /// The text of a finished process, without the ANSI codes.
    pub fn new(output: &Output) -> Self {
        let text = |bytes: &[u8]| testcolor::strip_ansi(&String::from_utf8_lossy(bytes));
        Self {
            code: output.status.code(),
            stdout: text(&output.stdout),
            stderr: text(&output.stderr),
        }
    }

    /// Asserts that the run exited with status 0, and gives the run back.
    #[track_caller]
    pub fn success(self) -> Self {
        assert_eq!(self.code, Some(0), "the run failed: {self:?}");
        self
    }

    /// Asserts that the run exited with status 1, and gives the run back.
    #[track_caller]
    pub fn failure(self) -> Self {
        assert_eq!(self.code, Some(1), "the run did not fail: {self:?}");
        self
    }
}

/// A private world: the fakes, a home directory, and a working directory.
pub struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    /// Makes the world. 1Password holds [`ITEM`] with two credentials, and no
    /// container runs.
    pub fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        for name in ["bin", "home", "work", "op", "running"] {
            std::fs::create_dir(root.path().join(name)).expect("a fixture directory");
        }
        let fixture = Self { root };
        fixture.install("op", FAKE_OP);
        fixture.install("docker", FAKE_DOCKER);
        fixture.item(ITEM, &[("credential", KEY_1), ("credential-2", KEY_2)]);
        fixture
    }

    /// Writes the fake `name` into the `bin` directory.
    fn install(&self, name: &str, script: &str) {
        let quoted = shellquote::shell_quote(&self.root.path().display().to_string());
        write_executable(
            self.root.path().join("bin").join(name),
            script.replace(DIRECTORY_MARK, &quoted),
        )
        .expect("a fake program");
    }

    /// Removes the fake `docker`, and gives a `PATH` that holds only the other
    /// fakes. No program on that path is a `docker`.
    pub fn path_without_docker(&self) -> PathBuf {
        let bin = self.root.path().join("bin");
        std::fs::remove_file(bin.join("docker")).expect("the fake docker");
        bin
    }

    /// Writes an answer file of a fake.
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.root.path().join(name), text).expect("a fixture file");
    }

    /// Makes a container `name` run with the WireGuard key `key`.
    pub fn runs(&self, name: &str, key: &str) {
        self.write(&format!("running/{name}"), key);
    }

    /// Stops the container `name`.
    pub fn stops(&self, name: &str) {
        std::fs::remove_file(self.root.path().join("running").join(name))
            .expect("a running container");
    }

    /// Makes `docker ps` fail with `message` on stderr.
    pub fn docker_is_down(&self, message: &str) {
        self.write("docker-down", message);
    }

    /// The working directory of each run, unless the run names another one.
    pub fn work(&self) -> PathBuf {
        self.root.path().join("work")
    }

    /// The home directory of each run.
    pub fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// Makes 1Password hold the item `path`, with `fields` as its labels and
    /// values. A field that is not a credential comes first.
    pub fn item(&self, path: &str, fields: &[(&str, &str)]) {
        let (vault, item) = path
            .strip_prefix("op://")
            .and_then(|rest| rest.split_once('/'))
            .expect("a path of an item");
        let mut all = vec![serde_json::json!({ "label": "username", "value": "not-a-key" })];
        all.extend(
            fields
                .iter()
                .map(|(label, value)| serde_json::json!({ "label": label, "value": value })),
        );
        let vault = self.root.path().join("op").join(vault);
        std::fs::create_dir_all(&vault).expect("a vault");
        std::fs::write(
            vault.join(format!("{item}.json")),
            serde_json::json!({ "title": item, "fields": all }).to_string(),
        )
        .expect("an item");
    }

    /// The arguments of each call that the fake `op` got, in order.
    pub fn op_calls(&self) -> Vec<String> {
        let log = self.root.path().join("op-calls.log");
        let text = std::fs::read_to_string(log).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Each call that the fake `docker` got, in order.
    pub fn docker_calls(&self) -> Vec<DockerCall> {
        let log = self.root.path().join("docker-calls.log");
        let text = std::fs::read_to_string(log).unwrap_or_default();
        text.lines()
            .map(|line| {
                let line = line.strip_suffix(SEPARATOR).expect("a complete line");
                let mut parts = line.split(SEPARATOR);
                let cwd = parts.next().expect("the working directory").into();
                let key = parts.next().expect("the key");
                DockerCall {
                    cwd,
                    key: key.strip_prefix("set:").map(str::to_owned),
                    args: parts.map(str::to_owned).collect(),
                }
            })
            .collect()
    }

    /// Each `docker compose <command>` call, in order.
    pub fn compose_calls(&self, command: &str) -> Vec<DockerCall> {
        self.docker_calls()
            .into_iter()
            .filter(|call| {
                call.args.first().is_some_and(|first| first == "compose")
                    && call.args.get(1).is_some_and(|second| second == command)
            })
            .collect()
    }

    /// The key that each `docker compose up` call got through its environment,
    /// in order.
    pub fn started_keys(&self) -> Vec<Option<String>> {
        self.compose_calls("up")
            .into_iter()
            .map(|call| call.key)
            .collect()
    }

    /// The command that starts `program` with `args` in `cwd`, in an empty
    /// environment that names only the fakes and the home directory.
    pub fn command(&self, program: impl AsRef<Path>, cwd: &Path, args: &[&str]) -> Command {
        // The system directories hold the shell of the generated scripts. A
        // fake comes first, thus a real `op` or `docker` there stays hidden.
        let path = format!("{}:/usr/bin:/bin", self.root.path().join("bin").display());
        let mut command = childenv::fixture_command(program.as_ref());
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home())
            .env("OP_CACHE_NOTIFY", "0");
        command
    }

    /// Generates the tunnel directory `name` below the working directory. The
    /// name is also the prefix of its container.
    #[track_caller]
    pub fn generate(&self, name: &str) -> PathBuf {
        self.run(&["generate", "--output-dir", name, "--container-prefix", name])
            .success();
        self.work().join(name)
    }

    /// Runs `vpn-tunnel` with `args` in the working directory.
    pub fn run(&self, args: &[&str]) -> Run {
        self.run_in(&self.work(), args)
    }

    /// Runs `vpn-tunnel` with `args` in `cwd`.
    pub fn run_in(&self, cwd: &Path, args: &[&str]) -> Run {
        let output = self
            .command(env!("CARGO_BIN_EXE_vpn-tunnel"), cwd, args)
            .output()
            .expect("vpn-tunnel starts");
        Run::new(&output)
    }
}

/// Each file below `directory` whose bytes hold `needle`.
///
/// The names of the files are data of the caller, thus the search reads every
/// file and trusts no list of names.
pub fn files_that_hold(directory: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).expect("a directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            found.extend(files_that_hold(&path, needle));
        } else {
            let bytes = std::fs::read(&path).expect("a file");
            if bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}
