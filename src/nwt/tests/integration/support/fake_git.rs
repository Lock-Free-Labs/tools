//! A fake `git` program for the tests that change what a git child of `nwt`
//! does.
//!
//! Unix only: the fake is a POSIX `sh` script that the Unix permission bits
//! make executable.

use std::path::PathBuf;

use super::path_with_first;

/// The first executable `git` on the `PATH` of this test process.
///
/// The test finds git where the shell finds it, and names no fixed path.
pub fn real_git() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
        .expect("an executable git on PATH")
}

/// A `git` program in a temporary directory that reacts when an argument of a
/// call is one of its trigger words, and hands each call to the real git.
///
/// A test puts [`FakeGit::path_env`] into the `PATH` of the `nwt` child only,
/// and never into the environment of the test process. `nwt` finds `git`
/// through `PATH`, so each git child of `nwt` runs the fake. A git child of git
/// itself does not, because git puts its own exec path first in `PATH`.
///
pub struct FakeGit {
    /// The directory that holds the fake. The fake goes away with it.
    dir: tempfile::TempDir,
}

/// The exit status of a git call that [`FakeGit::refusing`] refuses.
///
/// No real git exits with it, so a run that reports it reports the fake.
const FAKE_GIT_EXIT_STATUS: i32 = 97;

impl FakeGit {
    /// A fake that writes a line to stderr and exits with
    /// [`FAKE_GIT_EXIT_STATUS`] when an argument is one of `triggers`.
    pub fn refusing(triggers: &[&str]) -> Self {
        Self::reacting(
            triggers,
            &format!("echo \"fake git refuses $argument\" >&2; exit {FAKE_GIT_EXIT_STATUS}"),
        )
    }

    /// A fake that writes `word` to its stdout when an argument is `trigger`,
    /// and then runs the real git.
    pub fn writing_stdout(trigger: &str, word: &str) -> Self {
        Self::reacting(&[trigger], &format!("echo {word}"))
    }

    /// Write the fake: for each argument that is one of `triggers`, run the
    /// shell text `reaction`. Then run the real git with every argument.
    fn reacting(triggers: &[&str], reaction: &str) -> Self {
        Self::scripted(|real, _dir| {
            format!(
                "#!/bin/sh\n\
                 for argument in \"$@\"; do\n\
                 \x20 case \"$argument\" in\n\
                 \x20   {}) {reaction} ;;\n\
                 \x20 esac\n\
                 done\n\
                 exec '{real}' \"$@\"\n",
                triggers.join("|")
            )
        })
    }

    /// A fake that runs each call with the real git, and removes itself after
    /// the `git rev-parse HEAD` that follows `git read-tree`.
    ///
    /// That `rev-parse` is the last sparse step before `git hook run`. With
    /// [`FakeGit::alone_on_path`] as the `PATH` of the child, the start of
    /// `git hook run` then finds no `git`. The fake names `rm` by its full
    /// path, because that `PATH` holds no `rm`.
    pub fn vanishing_after_the_head_lookup() -> Self {
        Self::scripted(|real, dir| {
            let fake = format!("{dir}/git");
            let marker = format!("{dir}/read-tree-ran");
            format!(
                "#!/bin/sh\n\
                 for argument in \"$@\"; do\n\
                 \x20 case \"$argument\" in\n\
                 \x20   read-tree) : > '{marker}' ;;\n\
                 \x20   rev-parse) if [ -e '{marker}' ]; then\n\
                 \x20     '{real}' \"$@\"; status=$?; /bin/rm -f '{fake}'; exit $status\n\
                 \x20   fi ;;\n\
                 \x20 esac\n\
                 done\n\
                 exec '{real}' \"$@\"\n"
            )
        })
    }

    /// Write the fake as the text that `script` makes from the path of the real
    /// git and the directory of the fake, and make it executable.
    ///
    /// Both paths go into single quotes in the script, so neither can hold one.
    pub fn scripted(script: impl FnOnce(&str, &str) -> String) -> Self {
        let real = real_git();
        let real = real.to_str().expect("utf-8 git path");
        assert!(
            !real.contains('\''),
            "the git path goes into single quotes, so it cannot hold one: {real}"
        );

        let dir = tempfile::TempDir::new().expect("create the fake git directory");
        let dir_text = dir.path().to_str().expect("utf-8 fake git directory");
        assert!(
            !dir_text.contains('\''),
            "the fake git directory goes into single quotes, so it cannot hold one: {dir_text}"
        );

        let fake = dir.path().join("git");
        gitscratch::testing::executable::write_executable(&fake, script(real, dir_text))
            .expect("write the fake git");

        Self { dir }
    }

    /// True when a script of [`FakeGit::scripted`] wrote the file `name` into the
    /// directory of the fake.
    pub fn wrote(&self, name: &str) -> bool {
        self.dir.path().join(name).exists()
    }

    /// A `PATH` value that holds only the directory of the fake.
    ///
    /// Each git child of `nwt` finds the fake and no other `git`. The real git
    /// that the fake runs puts its own exec path first in `PATH`, so git still
    /// finds its own programs.
    pub fn alone_on_path(&self) -> std::ffi::OsString {
        self.dir.path().as_os_str().to_owned()
    }

    /// A `PATH` value with the directory of the fake first, and the `PATH` of
    /// this test process after it. See [`path_with_first`].
    pub fn path_env(&self) -> std::ffi::OsString {
        path_with_first(self.dir.path())
    }
}
