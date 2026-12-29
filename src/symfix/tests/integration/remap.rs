//! Tests of the anchored mode: a tree moved from one root to another, and the
//! run puts each broken target below the new root.
//!
//! Every test builds its own tree inside its own [`TempDir`] and calls
//! [`symfix::run`] with two `Vec<u8>` writers, so no test starts a process and
//! no test names a path it did not just make.
//!
//! **This tool deletes and recreates symbolic links.** No test in this file
//! names a path outside its own temporary directory, and every new test must
//! keep it that way.

#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use symfix::remap::Roots;
use symfix::{Fix, Options, Summary};
use tempfile::TempDir;

use crate::support::{broken_line, dir_at, link_at, options, run_with, Run, NOTHING_FIXED};

/// The name of the directory that held the tree. The fixtures do not make it,
/// because a tree that moved leaves no old root behind.
const OLD: &str = "old";

/// The name of the directory that holds the tree now.
const NEW: &str = "new";

/// How many directories a test tries before it gives up on an order of the walk.
const ORDER_ATTEMPTS: usize = 64;

/// Two broken links, in a directory of their own, in the order of the walk.
struct Ordered {
    /// The directory that holds the two links and nothing else.
    dir: PathBuf,
    /// The link that the walk comes to first.
    first: PathBuf,
    /// The link that the walk comes to after `first`.
    second: PathBuf,
}

/// A tree that moved from `old` to `new`, and a directory of links beside it.
struct Moved {
    /// The directory that holds everything below, which goes away with it.
    base: TempDir,
    /// The directory that held the tree. It is not there.
    old: PathBuf,
    /// The directory that holds the tree now.
    new: PathBuf,
    /// The directory that the tests put their links into.
    links: PathBuf,
}

impl Moved {
    /// A moved tree that holds `files`, each with its path below the root.
    fn with_files(files: &[&str]) -> Self {
        let base = TempDir::new().unwrap();
        let new = dir_at(base.path(), NEW);
        for file in files {
            let path = new.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"contents").unwrap();
        }
        Self {
            old: base.path().join(OLD),
            links: dir_at(base.path(), "links"),
            new,
            base,
        }
    }

    /// Two broken links that hold `first` and `second`, such that the walk of
    /// their directory comes to the link with `first` before the other one.
    ///
    /// The order of a walk is not defined. A file system orders a directory by
    /// name, by hash, or by age. Thus each attempt uses a new directory, and
    /// swaps the names and the order of creation. One of the four combinations
    /// fits each of those rules.
    fn walked_in_order(&self, first: &Path, second: &Path) -> Ordered {
        self.walked_in_order_by_name(first, |_| second.to_path_buf())
    }

    /// The same, for a second link whose target depends on the name of the first
    /// link. `second` gets that name.
    fn walked_in_order_by_name(&self, first: &Path, second: impl Fn(&str) -> PathBuf) -> Ordered {
        for attempt in 0..ORDER_ATTEMPTS {
            let dir = dir_at(&self.links, &attempt.to_string());
            let (first_name, second_name) = if attempt & 1 == 0 {
                ("a", "b")
            } else {
                ("b", "a")
            };
            let second = second(first_name);
            let mut links = [(first_name, first), (second_name, &second)];
            if attempt & 2 != 0 {
                links.reverse();
            }
            for (name, target) in links {
                link_at(&dir, name, target);
            }

            let ordered = Ordered {
                first: dir.join(first_name),
                second: dir.join(second_name),
                dir,
            };
            let report = run_with(&options(&ordered.dir)).out;
            let position = |link: &Path, target: &Path| {
                report
                    .find(&broken_line(link, &target.display().to_string()))
                    .unwrap()
            };
            if position(&ordered.first, first) < position(&ordered.second, &second) {
                return ordered;
            }
        }
        panic!("no directory of {ORDER_ATTEMPTS} attempts is walked in the order of the test");
    }

    /// The options of a run that scans everything and remaps `old` to `new`.
    fn options(&self) -> Options {
        self.options_to(&self.new, false)
    }

    /// The same, for a run that also looks for the name of a target.
    fn options_with_basename(&self) -> Options {
        self.options_to(&self.new, true)
    }

    /// The options of a run that scans everything and remaps `old` to `to`.
    fn options_to(&self, to: &Path, match_basename: bool) -> Options {
        Options {
            fix: Fix::Remap {
                roots: Roots::check(&self.old, to).unwrap(),
                match_basename,
            },
            ..options(self.base.path())
        }
    }
}

/// The line the tool writes for one repair the remapping made.
fn remapped_line(link: &Path, target: &Path) -> String {
    format!(
        "Fixed symlink by remapping: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn a_target_under_the_old_root_moves_to_the_same_path_under_the_new_root() {
    let tree = Moved::with_files(&["sub/foo.txt"]);
    let link = link_at(&tree.links, "link", tree.old.join("sub/foo.txt"));

    let run = run_with(&tree.options());

    let expected = tree.new.join("sub/foo.txt");
    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), expected);
    assert!(fs::metadata(&link).is_ok(), "the repaired link resolves");
    assert!(
        run.out.contains(&remapped_line(&link, &expected)),
        "the repair is reported: {:?}",
        run.out
    );
}

/// The line the tool writes for a link whose new target is not there.
fn missing_line(link: &Path, target: &Path) -> String {
    format!(
        "Cannot fix, the new target does not exist: {} -> {}\n",
        link.display(),
        target.display()
    )
}

/// The line the tool writes for a link whose new target goes through the broken
/// link at `broken`.
///
/// The tool names the place of that link. On macOS the temporary directory has
/// two spellings, thus this resolves the directory that holds the link.
fn through_broken_link_line(link: &Path, target: &Path, broken: &Path) -> String {
    let place = fs::canonicalize(broken.parent().unwrap())
        .unwrap()
        .join(broken.file_name().unwrap());
    format!(
        "Cannot fix, the new target goes through the broken link {}. Repair that link, then run \
         symfix again: {} -> {}\n",
        place.display(),
        link.display(),
        target.display()
    )
}

/// The line the tool writes for a link whose target is not under the old root.
fn outside_line(link: &Path, target: &Path) -> String {
    format!(
        "Left alone, the target is not under --from: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn a_new_target_that_does_not_exist_leaves_the_link_alone() {
    let tree = Moved::with_files(&["other.txt"]);
    let target = tree.old.join("foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            unfixable: 1,
            ..Summary::default()
        }
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(
        run.out,
        format!(
            "{}{}Found 1 broken symlink(s).\n{NOTHING_FIXED}",
            broken_line(&link, &target.display().to_string()),
            missing_line(&link, &tree.new.join("foo.txt"))
        )
    );
}

#[test]
fn a_target_outside_the_old_root_is_reported_and_left_alone() {
    // `older/foo.txt` starts with the text of the old root and does not sit
    // under it, and `new/er/foo.txt` is there. A remapping of text writes a
    // wrong target here, so the root must match by whole components.
    let tree = Moved::with_files(&["er/foo.txt"]);
    let target = tree.base.path().join("older/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            outside: 1,
            ..Summary::default()
        }
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(
        run.out,
        format!(
            "{}{}Found 1 broken symlink(s).\n{NOTHING_FIXED}\
             Left alone 1 symlink(s) whose target is not under --from.\n",
            broken_line(&link, &target.display().to_string()),
            outside_line(&link, &target)
        )
    );
}

#[test]
fn the_closing_lines_account_for_every_broken_link() {
    let tree = Moved::with_files(&["foo.txt"]);
    link_at(&tree.links, "repairable", tree.old.join("foo.txt"));
    link_at(&tree.links, "missing", tree.old.join("missing.txt"));
    link_at(&tree.links, "outside", tree.base.path().join("elsewhere"));

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 3,
            fixed: 1,
            unfixable: 1,
            outside: 1,
            errors: 0
        }
    );
    assert!(
        run.out.ends_with(
            "Found 3 broken symlink(s).\n\
             Fixed 1 symlink(s).\n\
             Could not fix 1 symlink(s).\n\
             Left alone 1 symlink(s) whose target is not under --from.\n"
        ),
        "{}",
        run.out
    );
}

#[test]
fn a_relative_target_stays_relative() {
    let tree = Moved::with_files(&["sub/foo.txt"]);
    let link = link_at(&tree.links, "link", "../old/sub/foo.txt");

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(
        fs::read_link(&link).unwrap(),
        Path::new("../new/sub/foo.txt")
    );
    assert!(fs::metadata(&link).is_ok(), "the repaired link resolves");
}

#[test]
fn a_relative_target_in_the_new_tree_does_not_leave_that_tree() {
    // The link moved with the tree, and its target names the old root. The new
    // target stays inside the tree, so the tree can move again.
    let tree = Moved::with_files(&["sub/foo.txt"]);
    let link = link_at(
        &dir_at(&tree.new, "a/b"),
        "link",
        "../../../old/sub/foo.txt",
    );

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(
        fs::read_link(&link).unwrap(),
        Path::new("../../sub/foo.txt")
    );
    assert!(fs::metadata(&link).is_ok(), "the repaired link resolves");
}

#[test]
fn a_relative_target_climbs_from_the_real_directory_of_its_link() {
    // The run names the links through an alias at a different depth. The
    // operating system resolves `..` from the real directory, so a target that
    // was built from the name of the alias climbs from the wrong place.
    let tree = Moved::with_files(&["foo.txt"]);
    let deep = dir_at(&tree.links, "a/b");
    let link = link_at(&deep, "link", "../../../old/foo.txt");
    let alias = link_at(tree.base.path(), "alias", &deep);

    let run = run_with(&Options {
        root: alias,
        ..tree.options()
    });

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(
        fs::read_link(&link).unwrap(),
        Path::new("../../../new/foo.txt")
    );
}

#[test]
fn a_target_that_climbs_out_of_the_old_root_is_outside_it() {
    // The text of this target starts with the old root, and the file that it
    // names does not sit there. `escaped.txt` is beside the new root, so a run
    // that only read the start of the text repairs the link.
    let tree = Moved::with_files(&["sub/foo.txt"]);
    fs::write(tree.base.path().join("escaped.txt"), b"contents").unwrap();
    let target = tree.old.join("sub/../../escaped.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(run.summary.outside, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), target);
}

#[test]
fn a_target_that_spells_the_old_root_in_another_way_is_under_it() {
    // An alias of the directory above the old root, and a step down and up
    // again, both name the same place. On macOS, `/tmp` and `/private/tmp` are
    // such a pair.
    let tree = Moved::with_files(&["foo.txt"]);
    let alias = link_at(tree.base.path(), "alias", tree.base.path());
    let through_alias = link_at(&tree.links, "a", alias.join("old/foo.txt"));
    let down_and_up = link_at(&tree.links, "b", tree.links.join("..").join("old/foo.txt"));

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 2, "{}", run.out);
    for link in [through_alias, down_and_up] {
        assert_eq!(fs::read_link(&link).unwrap(), tree.new.join("foo.txt"));
    }
}

#[test]
fn a_target_that_is_the_old_root_becomes_the_new_root() {
    let tree = Moved::with_files(&["foo.txt"]);
    let absolute = link_at(&tree.links, "absolute", &tree.old);
    let relative = link_at(&tree.links, "relative", "../old");
    let in_the_root = link_at(&tree.new, "in-the-root", "../old");

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 3, "{}", run.out);
    // `Path` ignores a separator at the end, so these compare the text.
    let text = |link: &Path| fs::read_link(link).unwrap().into_os_string();
    assert_eq!(text(&absolute), tree.new);
    assert_eq!(text(&absolute).len(), tree.new.as_os_str().len());
    assert_eq!(text(&relative), "../new");
    assert_eq!(text(&in_the_root), ".");
}

#[test]
fn a_separator_at_the_end_of_a_target_stays() {
    // Such a target names a directory, and a file does not answer for it.
    let tree = Moved::with_files(&["dir/foo.txt", "file"]);
    let mut directory = tree.old.join("dir").into_os_string();
    directory.push("/");
    let repairable = link_at(&tree.links, "repairable", &directory);
    let mut file = tree.old.join("file").into_os_string();
    file.push("/");
    let hopeless = link_at(&tree.links, "hopeless", &file);

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    let mut expected = tree.new.join("dir").into_os_string();
    expected.push("/");
    assert_eq!(
        fs::read_link(&repairable).unwrap().into_os_string(),
        expected
    );
    assert_eq!(fs::read_link(&hopeless).unwrap().into_os_string(), file);
}

#[test]
fn a_target_of_multibyte_characters_moves_whole() {
    let tree = Moved::with_files(&["日本語/café/🎉.txt"]);
    let absolute = link_at(&tree.links, "absolute", tree.old.join("日本語/café/🎉.txt"));
    let relative = link_at(&tree.links, "🔗", "../old/日本語/café/🎉.txt");

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 2, "{}", run.out);
    assert_eq!(
        fs::read_link(&absolute).unwrap(),
        tree.new.join("日本語/café/🎉.txt")
    );
    assert_eq!(
        fs::read_link(&relative).unwrap(),
        Path::new("../new/日本語/café/🎉.txt")
    );
}

/// Asserts that the pair is refused, and that the refusal opens with `opening`
/// and then names the path at fault.
#[track_caller]
fn assert_refused(from: &Path, to: &Path, opening: &str, at_fault: &Path) {
    let error = Roots::check(from, to).expect_err("the pair is refused");
    let expected = format!("{opening}: {}", at_fault.display());
    assert!(
        error.to_string().starts_with(&expected),
        "{error:?} does not start with {expected:?}"
    );
}

#[test]
fn an_old_root_that_is_gone_is_accepted() {
    // This is the normal case: the tree moved, so nothing is left at the old
    // root. Each other test of this file has such a root, and this one says it.
    let tree = Moved::with_files(&[]);
    assert!(!tree.old.exists());

    Roots::check(&tree.old, &tree.new).expect("the pair is accepted");
}

#[test]
fn an_old_root_below_a_file_is_accepted() {
    // A file on the way proves that nothing is below it, so that tree is gone.
    let tree = Moved::with_files(&["file"]);
    let below_a_file = tree.new.join("file").join("old");

    Roots::check(&below_a_file, &tree.new).expect("the pair is accepted");
}

#[test]
fn an_old_root_that_is_still_there_is_accepted_when_it_is_a_directory() {
    // A part of the tree can stay behind.
    let tree = Moved::with_files(&["foo.txt"]);
    dir_at(&tree.old, "stayed");
    let link = link_at(&tree.links, "link", tree.old.join("foo.txt"));

    let run = run_with(&tree.options());

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), tree.new.join("foo.txt"));
}

#[test]
fn an_old_root_that_is_a_file_is_refused() {
    let tree = Moved::with_files(&[]);
    fs::write(&tree.old, b"contents").unwrap();

    assert_refused(&tree.old, &tree.new, "--from is not a directory", &tree.old);
}

#[test]
fn an_old_root_that_is_a_file_with_a_separator_is_refused() {
    // The operating system does not go through a file, but the file is there.
    let tree = Moved::with_files(&[]);
    fs::write(&tree.old, b"contents").unwrap();
    let mut with_separator = tree.old.clone().into_os_string();
    with_separator.push("/");

    assert_refused(
        Path::new(&with_separator),
        &tree.new,
        "--from is not a directory",
        &tree.old,
    );
}

#[test]
fn a_new_root_that_is_missing_is_refused() {
    let tree = Moved::with_files(&[]);
    let missing = tree.base.path().join("missing");

    assert_refused(&tree.old, &missing, "Cannot read --to", &missing);
}

#[test]
fn a_new_root_that_is_a_file_is_refused() {
    let tree = Moved::with_files(&["file"]);
    let file = tree.new.join("file");

    assert_refused(&tree.old, &file, "--to is not a directory", &file);
}

#[test]
fn an_empty_root_is_refused() {
    // An empty path names no directory. A script gives one when its variable
    // has no value.
    let tree = Moved::with_files(&[]);
    let empty = Path::new("");

    assert_refused(empty, &tree.new, "Cannot read --from", empty);
    assert_refused(&tree.old, empty, "Cannot read --to", empty);
}

#[test]
fn a_new_root_that_is_spelled_with_dots_and_a_separator_gives_a_clean_target() {
    // `--to ../new/` is what a shell completes. The dots belong to the working
    // directory of the run and not to the target of a link.
    let tree = Moved::with_files(&["foo.txt"]);
    let file = link_at(&tree.links, "file", tree.old.join("foo.txt"));
    let root = link_at(&tree.links, "root", &tree.old);
    let real_new = fs::canonicalize(&tree.new).unwrap();
    let mut with_separator = tree.new.clone().into_os_string();
    with_separator.push("/");

    for (to, expected) in [
        (tree.links.join("../new"), &real_new),
        (PathBuf::from(with_separator), &tree.new),
    ] {
        let run = run_with(&Options {
            dry_run: true,
            ..tree.options_to(&to, false)
        });

        for (link, target) in [(&file, expected.join("foo.txt")), (&root, expected.clone())] {
            let line = format!(
                "Would fix symlink by remapping: {} -> {}\n",
                link.display(),
                target.display()
            );
            assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
        }
    }
}

#[test]
fn a_new_root_that_is_named_through_an_alias_is_still_one_place() {
    // The alias is at a different depth, so a path that climbs through it is
    // not the path that stays in the tree.
    let tree = Moved::with_files(&["sub/foo.txt", "real/bar.txt"]);
    let alias = link_at(&dir_at(tree.base.path(), "x/y"), "alias", &tree.new);
    let relative = link_at(&dir_at(&tree.new, "a"), "link", "../../old/sub/foo.txt");
    let its_own_target = link_at(&tree.new, "bar.txt", tree.old.join("bar.txt"));

    let run = run_with(&tree.options_to(&alias, true));

    assert_eq!(run.summary.fixed, 2, "{}", run.out);
    assert_eq!(
        fs::read_link(&relative).unwrap(),
        Path::new("../sub/foo.txt")
    );
    let by_name = alias.join("real/bar.txt");
    assert_eq!(fs::read_link(&its_own_target).unwrap(), by_name);
}

/// The line the tool writes for one repair the search for a name made.
fn matched_line(link: &Path, target: &Path) -> String {
    format!(
        "Fixed symlink by matching the basename: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn the_one_file_with_the_name_of_the_target_repairs_the_link() {
    let tree = Moved::with_files(&["reorganized/日本語.txt", "reorganized/other.txt"]);
    let absolute = link_at(&tree.links, "absolute", tree.old.join("sub/日本語.txt"));
    let relative = link_at(&tree.links, "relative", "../old/sub/日本語.txt");

    let run = run_with(&tree.options_with_basename());

    let expected = tree.new.join("reorganized/日本語.txt");
    assert_eq!(run.summary.fixed, 2, "{}", run.out);
    assert_eq!(fs::read_link(&absolute).unwrap(), expected);
    assert_eq!(
        fs::read_link(&relative).unwrap(),
        Path::new("../new/reorganized/日本語.txt"),
        "a relative target stays relative"
    );
    assert!(
        run.out.contains(&matched_line(&absolute, &expected)),
        "the repair is reported: {:?}",
        run.out
    );
}

#[test]
fn a_run_that_does_not_ask_for_the_name_does_not_look_for_it() {
    let tree = Moved::with_files(&["reorganized/foo.txt"]);
    let target = tree.old.join("sub/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), target);
}

#[test]
fn the_same_path_wins_over_the_same_name() {
    let tree = Moved::with_files(&["sub/foo.txt", "other/foo.txt"]);
    let link = link_at(&tree.links, "link", tree.old.join("sub/foo.txt"));

    let run = run_with(&tree.options_with_basename());

    let expected = tree.new.join("sub/foo.txt");
    assert_eq!(fs::read_link(&link).unwrap(), expected);
    assert!(
        run.out.contains(&remapped_line(&link, &expected)),
        "{}",
        run.out
    );
}

#[test]
fn a_target_outside_the_old_root_is_not_looked_for_by_name() {
    let tree = Moved::with_files(&["foo.txt"]);
    let target = tree.base.path().join("elsewhere/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options_with_basename());

    assert_eq!(run.summary.outside, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), target);
}

#[test]
fn a_dry_run_plans_the_match_of_a_name_and_changes_nothing() {
    let tree = Moved::with_files(&["reorganized/foo.txt"]);
    let target = tree.old.join("sub/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&Options {
        dry_run: true,
        ..tree.options_with_basename()
    });

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert!(
        run.out
            .contains("Would fix symlink by matching the basename: "),
        "{}",
        run.out
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
}

#[test]
fn two_files_with_the_name_of_the_target_leave_the_link_alone() {
    let tree = Moved::with_files(&["b/index.ts", "a/index.ts", "a/other.ts"]);
    let target = tree.old.join("sub/index.ts");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options_with_basename());

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            unfixable: 1,
            ..Summary::default()
        }
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    let target = target.display();
    assert_eq!(
        run.out,
        format!(
            "{}\
             Cannot fix, 2 files under --to have this name. Choose one by hand: {} -> {target}\n  \
             Candidate: {}\n  \
             Candidate: {}\n\
             Found 1 broken symlink(s).\n{NOTHING_FIXED}",
            broken_line(&link, &target.to_string()),
            link.display(),
            tree.new.join("a/index.ts").display(),
            tree.new.join("b/index.ts").display(),
        )
    );
}

#[test]
fn a_name_that_no_file_has_is_reported_as_such() {
    let tree = Moved::with_files(&["other.txt"]);
    let target = tree.old.join("sub/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options_with_basename());

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), target);
    let line = format!(
        "Cannot fix, the new target does not exist, and no file under --to has its name: \
         {} -> {}\n",
        link.display(),
        tree.new.join("sub/foo.txt").display()
    );
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_target_that_ends_in_two_dots_has_no_name_to_look_for() {
    let tree = Moved::with_files(&["foo.txt"]);
    let link = link_at(&tree.links, "link", tree.old.join("gone/.."));

    let run = run_with(&tree.options_with_basename());

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    let line = missing_line(&link, &tree.new.join("gone/.."));
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_link_and_a_directory_with_the_name_are_no_candidates() {
    // A link often has the name of its own target. One link here has it and
    // works, so a search that counted links finds a tie.
    let tree = Moved::with_files(&["real/foo.txt"]);
    dir_at(&tree.new, "dir/foo.txt");
    link_at(&dir_at(&tree.new, "x"), "foo.txt", "../real/foo.txt");
    let broken = link_at(
        &dir_at(&tree.new, "y"),
        "foo.txt",
        tree.old.join("sub/foo.txt"),
    );

    let run = run_with(&tree.options_with_basename());

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(
        fs::read_link(&broken).unwrap(),
        tree.new.join("real/foo.txt")
    );
}

#[test]
fn one_match_in_a_tree_that_was_not_read_whole_repairs_nothing() {
    // The closed directory can hold a second file with the name, so one match
    // does not prove that there is only one.
    let tree = Moved::with_files(&["open/foo.txt", "closed/foo.txt"]);
    let target = tree.old.join("sub/foo.txt");
    let link = link_at(&tree.links, "link", &target);
    let closed = tree.new.join("closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    // A process that runs as root reads such a directory, so the assertions only
    // run when the mode took effect.
    let still_readable = fs::read_dir(&closed).is_ok();
    // The walk of the links does not enter the new tree here, so each warning
    // below comes from the search.
    let options = Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    };

    let refused = run_with(&options);
    let after_the_refusal = fs::read_link(&link).unwrap();
    let skipped = run_with(&Options {
        skip: vec![OsString::from("closed")],
        ..options
    });

    // The mode goes back before any assertion, else a failing assertion would
    // leave a directory the temporary directory cannot delete.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();

    if !still_readable {
        let candidate = tree.new.join("open/foo.txt");
        assert_eq!(refused.summary.unfixable, 1, "{}", refused.out);
        assert_eq!(after_the_refusal, target);
        let warning = format!("Warning: cannot read {}", closed.display());
        assert!(refused.err.contains(&warning), "{}", refused.err);
        let line = format!(
            "Cannot fix, a directory under --to was not read, and it can hold a second file with \
             this name. Make it readable, or leave it out with --skip: {} -> {}\n  \
             Candidate: {}\n",
            link.display(),
            target.display(),
            candidate.display()
        );
        assert!(
            refused.out.contains(&line),
            "{line:?} is not in {}",
            refused.out
        );

        // `--skip` says that the caller knows what is in there.
        assert_eq!(skipped.summary.fixed, 1, "{}", skipped.out);
        assert_eq!(fs::read_link(&link).unwrap(), candidate);
    }
}

#[test]
fn no_match_in_a_tree_that_was_not_read_whole_does_not_say_that_there_is_none() {
    // The closed directory holds the one file with the name, so the run cannot
    // know that no file has it.
    let tree = Moved::with_files(&["closed/foo.txt", "open/other.txt"]);
    let target = tree.old.join("sub/foo.txt");
    let link = link_at(&tree.links, "link", &target);
    let closed = tree.new.join("closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    // A process that runs as root reads such a directory, so the assertions only
    // run when the mode took effect.
    let still_readable = fs::read_dir(&closed).is_ok();

    let run = run_with(&Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    });

    // The mode goes back before any assertion, else a failing assertion would
    // leave a directory the temporary directory cannot delete.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();

    if !still_readable {
        assert_eq!(run.summary.unfixable, 1, "{}", run.out);
        assert_eq!(fs::read_link(&link).unwrap(), target);
        let line = format!(
            "Cannot fix, the new target does not exist, and a directory under --to that was not \
             read can hold a file with its name. Make it readable, then run symfix again: \
             {} -> {}\n",
            link.display(),
            tree.new.join("sub/foo.txt").display()
        );
        assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
    }
}

#[test]
fn a_broken_link_at_the_new_path_is_not_replaced_by_a_file_with_its_name() {
    // `new/sub/chain.txt` is the right target, and it is a broken link itself
    // until a run repairs it. `backup/chain.txt` only has the same name.
    let tree = Moved::with_files(&["real.txt", "backup/chain.txt"]);
    let stale = tree.old.join("sub/chain.txt");
    let link = link_at(&tree.links, "link", &stale);
    let chain = link_at(
        &dir_at(&tree.new, "sub"),
        "chain.txt",
        tree.old.join("real.txt"),
    );
    // The walk does not reach the second link in this run, so the answer does
    // not depend on the order of the walk.
    let links_only = Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    };

    let run = run_with(&links_only);

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), stale);
    let line = through_broken_link_line(&link, &chain, &chain);
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);

    // After the second link works, the first one gets the right target.
    let repair_of_the_chain = run_with(&Options {
        root: tree.new.clone(),
        ..tree.options_with_basename()
    });
    assert_eq!(repair_of_the_chain.summary.fixed, 1);
    let run = run_with(&links_only);
    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), chain);
}

#[test]
fn a_link_whose_new_target_is_the_link_itself_is_still_looked_for_by_name() {
    // The new root holds links into the old one, so the same path below the new
    // root is the link that the run examines. That link is not a target.
    let tree = Moved::with_files(&["real/foo.txt"]);
    let link = link_at(&tree.new, "foo.txt", tree.old.join("foo.txt"));

    let exact = run_with(&tree.options());

    assert_eq!(exact.summary.unfixable, 1, "{}", exact.out);
    assert!(
        exact.out.contains(&missing_line(&link, &link)),
        "{}",
        exact.out
    );

    let by_name = run_with(&tree.options_with_basename());

    assert_eq!(by_name.summary.fixed, 1, "{}", by_name.out);
    assert_eq!(fs::read_link(&link).unwrap(), tree.new.join("real/foo.txt"));
}

/// The line the tool writes for a link whose new target gives no answer.
fn unreadable_line(link: &Path, target: &Path, error: &io::Error) -> String {
    format!(
        "Cannot fix, symfix cannot read the new target ({error}). Remove the cause, then run \
         symfix again: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn a_new_target_behind_a_loop_of_links_is_not_called_absent() {
    // A loop gives each user an error that is not absence, also root.
    let tree = Moved::with_files(&["x/foo.txt"]);
    link_at(&tree.new, "loop", "loop");
    link_at(&tree.new, "self.txt", "self.txt");
    let links = [
        ("through-a-loop", "loop/foo.txt"),
        ("to-a-loop", "self.txt"),
    ]
    .map(|(name, below)| {
        let stale = tree.old.join(below);
        let link = link_at(&tree.links, name, &stale);
        (link, stale, tree.new.join(below))
    });

    for options in [tree.options(), tree.options_with_basename()] {
        // The walk does not reach the loops, so the report holds only the two
        // links.
        let run = run_with(&Options {
            root: tree.links.clone(),
            verbose: true,
            ..options
        });

        assert_eq!(run.summary.unfixable, 2, "{}", run.out);
        assert_eq!(run.summary.fixed, 0, "{}", run.out);
        for (link, stale, new_target) in &links {
            assert_eq!(&fs::read_link(link).unwrap(), stale);
            let error = fs::metadata(new_target).unwrap_err();
            let line = unreadable_line(link, new_target, &error);
            assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
        }
        assert!(!run.err.contains("does not exist"), "{}", run.err);
    }
}

#[test]
fn a_new_target_in_a_closed_directory_is_not_replaced_by_a_file_with_its_name() {
    // `x/foo.txt` only has the name of the right target. `--skip` keeps the
    // search out of the closed directory, so nothing else stops that repair.
    let tree = Moved::with_files(&["private/foo.txt", "x/foo.txt"]);
    link_at(&tree.new, "alias.txt", "private/foo.txt");
    let links = [
        ("into-the-directory", "private/foo.txt"),
        ("to-a-link-into-it", "alias.txt"),
    ]
    .map(|(name, below)| {
        let stale = tree.old.join(below);
        let link = link_at(&tree.links, name, &stale);
        (link, stale, tree.new.join(below))
    });
    let closed = tree.new.join("private");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    // A process that runs as root reads such a directory, so the assertions only
    // run when the mode took effect.
    let still_readable = fs::read_dir(&closed).is_ok();

    let run = run_with(&Options {
        root: tree.links.clone(),
        skip: vec![OsString::from("private")],
        ..tree.options_with_basename()
    });
    let results = links.map(|(link, stale, new_target)| {
        let held = fs::read_link(&link).unwrap();
        let error = fs::metadata(&new_target).err();
        (link, stale, new_target, held, error)
    });

    // The mode goes back before any assertion, else a failing assertion would
    // leave a directory the temporary directory cannot delete.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();

    if !still_readable {
        for (link, stale, new_target, held, error) in results {
            assert_eq!(held, stale, "{}", run.out);
            let line = unreadable_line(&link, &new_target, &error.unwrap());
            assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
        }
    }
}

#[test]
fn a_directory_that_became_a_file_does_not_stop_the_search_for_the_name() {
    // `a` was a directory in the old tree, and it is a file in the new one.
    let tree = Moved::with_files(&["a", "b/foo.txt"]);
    let stale = tree.old.join("a/foo.txt");
    let link = link_at(&tree.links, "link", &stale);

    let run = run_with(&tree.options());

    assert_eq!(fs::read_link(&link).unwrap(), stale);
    let line = missing_line(&link, &tree.new.join("a/foo.txt"));
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);

    let run = run_with(&tree.options_with_basename());

    let expected = tree.new.join("b/foo.txt");
    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), expected);
    let line = matched_line(&link, &expected);
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_new_target_that_ends_in_a_separator_after_a_file_is_reported_as_absent() {
    // The entry at each new path works, so it is no broken link.
    let tree = Moved::with_files(&["real.txt"]);
    link_at(&tree.new, "alias.txt", "real.txt");
    let links = [("to-a-file", "real.txt/"), ("to-a-link", "alias.txt/")].map(|(name, below)| {
        let link = link_at(&tree.links, name, tree.old.join(below));
        (link, tree.new.join(below))
    });

    let run = run_with(&Options {
        root: tree.links.clone(),
        ..tree.options()
    });

    for (link, new_target) in &links {
        let line = missing_line(link, new_target);
        assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
    }
    assert!(
        !run.out.contains("goes through the broken link"),
        "{}",
        run.out
    );
}

#[test]
fn a_link_at_the_new_path_that_goes_through_a_file_is_not_replaced() {
    // `new/chain.txt` is the right target, and it does not work.
    // `backup/chain.txt` only has the same name.
    let tree = Moved::with_files(&["real.txt", "backup/chain.txt"]);
    let chain = link_at(&tree.new, "chain.txt", "real.txt/x");
    let stale = tree.old.join("chain.txt");
    let link = link_at(&tree.links, "link", &stale);

    let run = run_with(&Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    });

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), stale);
    let line = through_broken_link_line(&link, &chain, &chain);
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_broken_link_on_the_way_that_leads_out_of_the_new_root_is_not_replaced() {
    // `new/hop/foo.txt` is the right target after `new/hop` works.
    // `other/foo.txt` only has the same name.
    let tree = Moved::with_files(&["other/foo.txt"]);
    let gone = tree.base.path().join("gone");
    let hop = link_at(&tree.new, "hop", &gone);
    let stale = tree.old.join("hop/foo.txt");
    let link = link_at(&tree.links, "link", &stale);
    let new_target = tree.new.join("hop/foo.txt");
    let line = through_broken_link_line(&link, &new_target, &hop);

    for options in [tree.options(), tree.options_with_basename()] {
        let run = run_that_was_planned(&Options {
            root: tree.links.clone(),
            ..options
        });

        assert_eq!(run.summary.unfixable, 1, "{}", run.out);
        assert_eq!(fs::read_link(&link).unwrap(), stale);
        assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
    }

    fs::write(
        dir_at(tree.base.path(), "gone").join("foo.txt"),
        b"contents",
    )
    .unwrap();
    let run = run_that_was_planned(&Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    });

    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), new_target);
}

#[test]
fn a_broken_link_on_the_way_that_goes_through_a_file_is_not_replaced() {
    let tree = Moved::with_files(&["real", "other/foo.txt"]);
    let hop = link_at(&tree.new, "hop", "real/x");
    let stale = tree.old.join("hop/foo.txt");
    let link = link_at(&tree.links, "link", &stale);

    let run = run_that_was_planned(&Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    });

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), stale);
    let line = through_broken_link_line(&link, &tree.new.join("hop/foo.txt"), &hop);
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_target_through_a_broken_link_to_a_release_waits_for_that_link() {
    // A search by name drops `current` from the path. The link then stays on
    // one release.
    let tree = Moved::with_files(&["releases/42/bin/tool"]);
    let current = link_at(&tree.new, "current", tree.old.join("releases/42"));
    let stale = tree.old.join("current/bin/tool");
    let link = link_at(&tree.links, "link", &stale);
    let new_target = tree.new.join("current/bin/tool");
    let links_only = Options {
        root: tree.links.clone(),
        ..tree.options_with_basename()
    };

    let run = run_that_was_planned(&links_only);

    assert_eq!(run.summary.unfixable, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), stale);
    let line = through_broken_link_line(&link, &new_target, &current);
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);

    let repair_of_current = run_that_was_planned(&Options {
        root: tree.new.clone(),
        ..tree.options()
    });
    assert_eq!(
        repair_of_current.summary.fixed, 1,
        "{}",
        repair_of_current.out
    );
    let run = run_that_was_planned(&links_only);
    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), new_target);
}

#[test]
fn a_new_target_through_the_link_of_the_repair_is_still_looked_for_by_name() {
    // The link of this repair is on the way to its own new target. That path
    // can never work, thus the name is the one clue that is left.
    let tree = Moved::with_files(&["real/foo.txt"]);
    let link = link_at(&tree.new, "a", tree.old.join("a/foo.txt"));

    let exact = run_that_was_planned(&tree.options());

    assert_eq!(exact.summary.unfixable, 1, "{}", exact.out);
    let line = missing_line(&link, &tree.new.join("a/foo.txt"));
    assert!(
        exact.out.contains(&line),
        "{line:?} is not in {}",
        exact.out
    );

    let by_name = run_that_was_planned(&tree.options_with_basename());

    assert_eq!(by_name.summary.fixed, 1, "{}", by_name.out);
    assert_eq!(fs::read_link(&link).unwrap(), tree.new.join("real/foo.txt"));
}

/// Runs `options` as a dry run, and then for real on the same tree.
fn dry_then_real(options: &Options) -> (Run, Run) {
    let planned = run_with(&Options {
        dry_run: true,
        ..options.clone()
    });
    let made = run_with(options);
    (planned, made)
}

/// The real run, after a dry run that reported each thing that it did.
fn run_that_was_planned(options: &Options) -> Run {
    let (planned, made) = dry_then_real(options);
    assert_eq!(planned.out.replace("Would fix", "Fixed"), made.out);
    assert_eq!(planned.summary, made.summary, "{}", planned.out);
    made
}

#[test]
fn a_dry_run_sees_the_link_that_an_earlier_repair_makes_work() {
    let tree = Moved::with_files(&["real.txt"]);
    let links = tree.walked_in_order(&tree.old.join("real.txt"), &tree.old.join("hop.txt"));
    link_at(&tree.new, "hop.txt", &links.first);

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 2,
            ..Summary::default()
        },
        "{}",
        run.out
    );
}

#[test]
fn a_dry_run_sees_a_chain_of_relative_targets_below_an_alias_of_the_root() {
    let tree = Moved::with_files(&["real.txt"]);
    let old = Path::new("../..").join(OLD);
    let links = tree.walked_in_order(&old.join("real.txt"), &old.join("hop.txt"));
    let first = links.first.strip_prefix(tree.base.path()).unwrap();
    link_at(&tree.new, "hop.txt", Path::new("..").join(first));
    // The walk gives each link its path through the alias, and not its place.
    let root = link_at(tree.base.path(), "alias", &links.dir);

    let run = run_that_was_planned(&Options {
        root,
        ..tree.options()
    });

    assert_eq!(run.summary.fixed, 2, "{}", run.out);
}

#[test]
fn a_dry_run_goes_through_a_planned_link_that_is_a_directory_on_the_way() {
    let tree = Moved::with_files(&["dir/inner.txt"]);
    let links = tree.walked_in_order(&tree.old.join("dir"), &tree.old.join("hop/inner.txt"));
    link_at(&tree.new, "hop", &links.first);

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 2,
            ..Summary::default()
        },
        "{}",
        run.out
    );
}

#[test]
fn a_dry_run_does_not_report_a_link_that_an_earlier_repair_makes_work() {
    let tree = Moved::with_files(&["real.txt"]);
    let hop = tree.base.path().join("hop");
    let links = tree.walked_in_order(&tree.old.join("real.txt"), &hop);
    link_at(tree.base.path(), "hop", &links.first);

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            fixed: 1,
            ..Summary::default()
        },
        "{}",
        run.out
    );
}

#[test]
fn a_dry_run_sees_the_old_root_through_a_planned_link_that_leads_to_it() {
    let mut tree = Moved::with_files(&["foo", "b/keep"]);
    tree.old = tree.new.join("b");
    let hop = tree.base.path().join("hop");
    let links = tree.walked_in_order(&tree.old.join("b"), &hop.join("foo"));
    link_at(tree.base.path(), "hop", &links.first);

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 2,
            ..Summary::default()
        },
        "{}",
        run.out
    );
}

#[test]
fn a_dry_run_sees_a_gone_old_root_through_a_planned_link_that_leads_above_it() {
    let tree = Moved::with_files(&["foo.txt"]);
    link_at(&tree.new, "up", tree.base.path());
    let hop = tree.base.path().join("hop");
    let links = tree.walked_in_order(&tree.old.join("up"), &hop.join("old/foo.txt"));
    link_at(tree.base.path(), "hop", &links.first);

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 2,
            ..Summary::default()
        },
        "{}",
        run.out
    );
}

#[test]
fn a_dry_run_finds_the_broken_link_that_is_behind_a_planned_one() {
    let tree = Moved::with_files(&["other/foo.txt"]);
    let second = tree.old.join("hop/foo.txt");
    let links = tree.walked_in_order(&tree.old.join("dir"), &second);
    link_at(&tree.new, "hop", &links.first);
    link_at(&dir_at(&tree.new, "dir"), "foo.txt", "nowhere");

    let run = run_that_was_planned(&Options {
        root: links.dir,
        ..tree.options_with_basename()
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 1,
            unfixable: 1,
            ..Summary::default()
        },
        "{}",
        run.out
    );
    assert_eq!(fs::read_link(&links.second).unwrap(), second);
}

#[test]
fn a_dry_run_keeps_the_separator_at_the_end_of_a_target_behind_a_planned_link() {
    // The directory of the two links is the new root, so the first link gets the
    // bare name `real.txt`. No directory is then on the way from the separator
    // to the file. With one there, the kernel of macOS 26 can forget the
    // separator, and the real run then takes the file.
    let tree = Moved::with_files(&[]);
    let links = tree.walked_in_order_by_name(Path::new("../../old/real.txt"), |first| {
        tree.old.join(first).join("")
    });
    fs::write(links.dir.join("real.txt"), b"contents").unwrap();

    let run = run_that_was_planned(&Options {
        root: links.dir.clone(),
        ..tree.options_to(&links.dir, false)
    });

    assert_eq!(
        run.summary,
        Summary {
            broken: 2,
            fixed: 1,
            unfixable: 1,
            ..Summary::default()
        },
        "{}",
        run.out
    );
    assert_eq!(fs::read_link(&links.first).unwrap(), Path::new("real.txt"));
    let line = missing_line(&links.second, &links.first.join(""));
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}

#[test]
fn a_dry_run_ends_on_a_loop_that_a_planned_repair_closes() {
    let tree = Moved::with_files(&[]);
    let new_dir = dir_at(&tree.new, "dir");
    let links = tree.walked_in_order(&tree.old.join("dir"), &tree.old.join("dir/back"));
    link_at(&new_dir, "back", links.first.join("back"));

    let (planned, made) = dry_then_real(&Options {
        root: links.dir,
        ..tree.options()
    });

    // The two reports are not compared, because the text of the error that the
    // system gives for a loop ends in a number of its own.
    assert_eq!(planned.summary, made.summary, "{}", planned.out);
    assert_eq!(
        made.summary,
        Summary {
            broken: 2,
            fixed: 1,
            unfixable: 1,
            ..Summary::default()
        },
        "{}",
        made.out
    );
}

#[test]
fn a_broken_link_at_a_new_path_that_ends_in_a_separator_is_reported_as_such() {
    let tree = Moved::with_files(&[]);
    let link = link_at(&tree.links, "link", tree.old.join("dir/"));
    link_at(&tree.new, "dir", "nowhere");

    let run = run_with(&Options {
        root: tree.links.clone(),
        ..tree.options()
    });

    let line = through_broken_link_line(&link, &tree.new.join("dir/"), &tree.new.join("dir"));
    assert!(run.out.contains(&line), "{line:?} is not in {}", run.out);
}
