//! The harness of the tests that prove a ban of `clippy.toml`.
//!
//! A ban test builds a small workspace on disk, runs the real clippy on it, and
//! checks which lines of the fixture the ban reports. [`BanFixture`] holds what
//! one ban test states, and it does the rest.
//!
//! Each syntactic form lives in its own module file. A diagnostic then maps to
//! one form by the name of its file.
//!
//! The fixture reads the real `clippy.toml` of this repository. The run sets
//! `CLIPPY_CONF_DIR` to the repository root, so no copy of the file can drift
//! from the original.
//!
//! The fixture holds a stand-in for the crate that the ban names. Clippy matches
//! a banned path by the name of the crate and the path of the item. The stand-in
//! is thus enough, and the fixture builds in seconds without a registry.
//!
//! A run that gives no compiler message passes the sanity check of
//! [`BanFixture::diagnostics`] only when clippy exits with status 0. A run that
//! failed to build and gave no message fails that check. A healthy run that gave
//! no message fails the positive test, because it found no ban diagnostic. Thus a
//! broken fixture and a quiet ban both fail, and each one fails with its own
//! message.
//!
//! Parallel safety: the fixture and its target directory live in one
//! `tempfile::TempDir`. No function here sets a variable in its own process.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;

/// The lint that a ban in `disallowed-types` raises.
pub const TYPES_LINT: &str = "clippy::disallowed_types";
/// The lint that a ban in `disallowed-methods` raises.
pub const METHODS_LINT: &str = "clippy::disallowed_methods";

/// One module file of the fixture: its name, the lint that the ban must raise on
/// it, and its source. A `None` lint means that the file must raise nothing.
pub type Form = (&'static str, Option<&'static str>, &'static str);

/// Each ban diagnostic, as a pair of the module file name and the lint code.
pub type Diagnostics = BTreeSet<(String, String)>;

/// What one ban test states.
pub struct BanFixture {
    /// The name of the crate that the ban names.
    pub package: &'static str,
    /// The source of the stand-in for that crate.
    pub stand_in: &'static str,
    /// The second name under which the fixture depends on the crate, so that a
    /// form can use a renamed dependency.
    pub alias: &'static str,
    /// The module files of the fixture.
    pub forms: &'static [Form],
}

impl BanFixture {
    /// Asserts that `found` holds the lint of each form that states one.
    pub fn assert_each_form_is_banned(&self, found: &Diagnostics) {
        let expected = self.expected_bans();
        assert!(
            expected.is_subset(found),
            "the ban missed a form.\nexpected at least: {expected:#?}\nfound: {found:#?}"
        );
    }

    /// Asserts that `found` holds no file other than the forms that state a lint.
    /// The exempt form and the clean form are such other files.
    pub fn assert_no_other_file_is_flagged(&self, found: &Diagnostics) {
        let expected = self.expected_bans();
        let flagged: BTreeSet<&str> = expected.iter().map(|(file, _)| file.as_str()).collect();
        let stray: Vec<_> = found
            .iter()
            .filter(|(file, _)| !flagged.contains(file.as_str()))
            .collect();
        assert!(stray.is_empty(), "the ban flagged {stray:#?}");
    }

    /// The pairs of module file and lint that the ban must raise.
    fn expected_bans(&self) -> Diagnostics {
        self.forms
            .iter()
            .filter_map(|(file, lint, _)| lint.map(|lint| ((*file).to_string(), lint.to_string())))
            .collect()
    }

    /// Builds the fixture workspace in `temp` and returns its root.
    fn build(&self, temp: &TempDir) -> PathBuf {
        let Self {
            package,
            stand_in,
            alias,
            forms,
        } = self;
        let root = temp.path().join("fixture");
        // Cargo refuses two dependencies on one package under two names. A second
        // package of the same name, at another path, is a different package.
        let copy = format!("{package}-copy");
        write(
            &root,
            "Cargo.toml",
            &format!("[workspace]\nresolver = \"2\"\nmembers = [\"user\"]\nexclude = [\"{package}\", \"{copy}\"]\n"),
        );
        for (directory, version) in [(*package, "0.0.0"), (copy.as_str(), "0.0.1")] {
            write(
                &root,
                &format!("{directory}/Cargo.toml"),
                &format!("[package]\nname = \"{package}\"\nversion = \"{version}\"\nedition = \"2021\"\npublish = false\n\n[workspace]\n"),
            );
            write(&root, &format!("{directory}/src/lib.rs"), stand_in);
        }
        write(
            &root,
            "user/Cargo.toml",
            &format!("[package]\nname = \"user\"\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\n{package} = {{ path = \"../{package}\" }}\n{alias} = {{ package = \"{package}\", path = \"../{copy}\" }}\n"),
        );
        let mut lib = String::new();
        for (file, _, source) in *forms {
            let module = file.trim_end_matches(".rs");
            lib.push_str(&format!("pub mod {module};\n"));
            write(&root, &format!("user/src/{file}"), source);
        }
        write(&root, "user/src/lib.rs", &lib);
        root
    }

    /// Runs clippy on the fixture and returns each ban diagnostic.
    pub fn diagnostics(&self) -> Diagnostics {
        let temp = TempDir::new().expect("create the temporary directory");
        let root = self.build(&temp);
        let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("resolve the repository root");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());

        let output = childenv::fixture_command(cargo)
            .args([
                "clippy",
                "--offline",
                "--quiet",
                "--message-format=json",
                "-p",
                "user",
            ])
            .current_dir(&root)
            .env("CLIPPY_CONF_DIR", &repository)
            .env("CARGO_TARGET_DIR", temp.path().join("target"))
            .env_remove("RUSTFLAGS")
            .env_remove("RUSTDOCFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_BUILD_RUSTFLAGS")
            .env_remove("CARGO_BUILD_TARGET")
            .env_remove("CARGO_BUILD_TARGET_DIR")
            .env_remove("CARGO_BUILD_RUSTC_WRAPPER")
            .env_remove("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER")
            .output()
            .expect("start cargo clippy");

        let mut messages = 0_usize;
        let mut found = BTreeSet::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if value["reason"] != "compiler-message" {
                continue;
            }
            messages += 1;
            let Some(code) = value["message"]["code"]["code"].as_str() else {
                continue;
            };
            if code != TYPES_LINT && code != METHODS_LINT {
                continue;
            }
            let spans = value["message"]["spans"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let Some(file) = spans
                .iter()
                .find(|span| span["is_primary"] == true)
                .and_then(|span| span["file_name"].as_str())
            else {
                continue;
            };
            let Some(name) = Path::new(file)
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|_| file.contains("user/src/"))
            else {
                continue;
            };
            found.insert((name.to_string(), code.to_string()));
        }
        // The stand-in compiles without a message, so a run that is healthy and
        // finds nothing gives no message at all. That run cannot be told from a
        // run that failed to build, so the exit status decides between the two.
        assert!(
            messages > 0 || output.status.success(),
            "cargo clippy produced no compiler message and failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        found
    }
}

/// Writes the fixture file `relative` under `root`, with its directories.
fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("a fixture path has a parent"))
        .expect("create the fixture directory");
    fs::write(&path, text).expect("write the fixture file");
}
