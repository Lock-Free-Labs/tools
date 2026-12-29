//! A run of the real binary, and a controller for it to talk to.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Stdio;
use std::thread;

/// The prefix of each variable that `ufa` reads.
const SETTING_PREFIX: &str = "UNIFI_";

/// One answer of a [`Controller`]: a part of the request line, and the JSON
/// body for each request whose line holds that part.
pub type Route = (&'static str, String);

/// A controller on this machine. It answers until the test process ends.
pub struct Controller {
    /// The URL that `ufa` gets, for example `http://127.0.0.1:52341`.
    pub url: String,
}

impl Controller {
    /// Start a controller on a port that the system picks.
    ///
    /// # Arguments
    ///
    /// * `routes` - The answers. The first route that matches a request gives
    ///   its answer, so a longer path comes before a shorter one.
    ///
    /// # Returns
    ///
    /// The controller, which accepts connections already.
    pub fn start(routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port exists");
        let address = listener.local_addr().expect("a bound listener has a port");

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // A client that hangs up is the fault of one run of `ufa`, and
                // the test of that run reports it.
                let _ = answer(stream, &routes);
            }
        });

        Self {
            url: format!("http://{address}"),
        }
    }
}

/// Read one request, and write its answer.
///
/// # Arguments
///
/// * `stream` - The connection that carries the request.
/// * `routes` - The answers of the controller.
///
/// # Errors
///
/// Returns an error if the client closes the connection early.
fn answer(mut stream: TcpStream, routes: &[Route]) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    // The rest of the head ends with an empty line, and a GET has no body.
    let mut header = String::new();
    while reader.read_line(&mut header)? > "\r\n".len() {
        header.clear();
    }

    let (status, body) = routes
        .iter()
        .find(|(part, _)| request.contains(part))
        .map_or(("404 Not Found", "{}"), |(_, body)| ("200 OK", body));
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// What one run of `ufa` gave.
#[derive(Debug)]
pub struct Run {
    /// The exit status, or `None` when a signal ended the run.
    pub status: Option<i32>,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

/// The home directory of a person who uses `ufa`, with no settings of the person
/// who runs the tests.
pub struct Home {
    /// The directory. Its drop removes it.
    directory: tempfile::TempDir,
}

impl Home {
    /// A home directory with no config file.
    ///
    /// # Returns
    ///
    /// The home directory.
    pub fn empty() -> Self {
        Self {
            directory: tempfile::tempdir().expect("a temporary directory"),
        }
    }

    /// A home directory with a config file.
    ///
    /// # Arguments
    ///
    /// * `text` - The text of the config file.
    ///
    /// # Returns
    ///
    /// The home directory.
    pub fn with_config(text: &str) -> Self {
        let home = Self::empty();
        let path = home.config_path();
        let directory = path.parent().expect("the config file is in a directory");
        std::fs::create_dir_all(directory).expect("a config directory");
        std::fs::write(&path, text).expect("a config file");
        home
    }

    /// The path of the config file. Each platform has its own, so `ufa` gives
    /// it.
    ///
    /// # Returns
    ///
    /// The path, also when there is no config file.
    pub fn config_path(&self) -> PathBuf {
        let run = self.run(&[], &["config", "path"]);
        assert_eq!(run.status, Some(0), "got {run:?}");
        PathBuf::from(run.stdout.trim_end())
    }

    /// Run `ufa` in this home directory.
    ///
    /// # Arguments
    ///
    /// * `variables` - The variables that the run gets.
    /// * `arguments` - The command line, without the name of the program.
    ///
    /// # Returns
    ///
    /// What the run gave.
    pub fn run(&self, variables: &[(&str, &str)], arguments: &[&str]) -> Run {
        let home = self.directory.path();
        let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_ufa"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with(SETTING_PREFIX) {
                command.env_remove(name);
            }
        }

        let output = command
            .args(arguments)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("NO_PROXY", "127.0.0.1")
            .envs(variables.iter().copied())
            .current_dir(home)
            .stdin(Stdio::null())
            .output()
            .expect("ufa starts");

        Run {
            status: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("standard output is text"),
            stderr: String::from_utf8(output.stderr).expect("standard error is text"),
        }
    }
}

/// Run `ufa` in a home directory of its own.
///
/// # Arguments
///
/// * `controller` - The controller that the run gets a URL and a key for. With
///   `None`, the run has neither.
/// * `arguments` - The command line, without the name of the program.
///
/// # Returns
///
/// What the run gave.
pub fn ufa(controller: Option<&Controller>, arguments: &[&str]) -> Run {
    let variables = controller.map_or_else(Vec::new, |controller| {
        vec![
            ("UNIFI_URL", controller.url.as_str()),
            ("UNIFI_API_KEY", "a-key"),
        ]
    });

    Home::empty().run(&variables, arguments)
}
