//! A dry run and a real run of the anchored mode, compared over many small
//! trees.
//!
//! Every tree sits inside a `TempDir` of its own, and no link of a tree leads
//! out of it.

#![cfg(unix)]

use std::fs;

use symfix::remap::Roots;
use symfix::{Fix, Options};
use tempfile::TempDir;

use crate::support::{dir_at, link_at, options, run_with};

/// The values of `--from`: a directory that is gone, and one that is there.
const FROMS: [&str; 2] = ["old", "new/b"];

/// Where the link `hop` of a tree leads.
const HOPS: [&str; 4] = ["links/a", "links/z/", "nowhere", "new/hop"];

/// What each of the two walked links can hold. `{F}` is the value of `--from`.
const TARGETS: [&str; 15] = [
    "{F}/foo",
    "{F}/b",
    "{F}/up",
    "{F}/hop",
    "{F}/hop/foo",
    "{F}/foo/x",
    "hop",
    "hop/foo",
    "hop/old/foo",
    "hop/b/foo",
    "hop/../foo",
    "links/a/foo",
    "links/z/old/foo",
    "links/z",
    "nowhere",
];

/// The number of different trees that the message of a failure shows.
const SHOWN: usize = 3;

/// One tree, and the options that the two runs over it share.
#[derive(Debug, Clone, Copy)]
struct Tree {
    from: &'static str,
    match_basename: bool,
    absolute: bool,
    hop: &'static str,
    a: &'static str,
    z: &'static str,
}

impl Tree {
    /// Whether `links/a` leads to the file `new/foo` through the separator at the
    /// end of `hop`.
    ///
    /// That separator says "directory", so the system must refuse the path. The
    /// kernel of macOS 26 forgets the separator when a directory on the rest of
    /// the way is not in its name cache, and the path then works. The two runs
    /// can thus get different answers, and `symfix` cannot change that.
    ///
    /// `a_dry_run_keeps_the_separator_at_the_end_of_a_target_behind_a_planned_link`
    /// has no directory on the rest of the way, so it does the test of the
    /// separator before a file.
    fn leads_to_a_file_through_a_separator(&self) -> bool {
        self.hop.ends_with('/') && self.a == "hop" && self.z == "{F}/foo"
    }
}

/// Each tree of the enumeration that the system gives one answer for.
fn trees() -> Vec<Tree> {
    let mut trees = Vec::new();
    for from in FROMS {
        for match_basename in [false, true] {
            for absolute in [false, true] {
                for hop in HOPS {
                    for a in TARGETS {
                        trees.extend(TARGETS.map(|z| Tree {
                            from,
                            match_basename,
                            absolute,
                            hop,
                            a,
                            z,
                        }));
                    }
                }
            }
        }
    }
    trees.retain(|tree| !tree.leads_to_a_file_through_a_separator());
    trees
}

/// Makes `tree` in `base`, and gives the options of a real run over its links.
fn build(base: &TempDir, tree: Tree) -> Options {
    let base = base.path();
    let new = dir_at(base, "new");
    let links = dir_at(base, "links");
    fs::write(new.join("foo"), b"contents").unwrap();
    dir_at(&new, "b");
    fs::write(dir_at(&new, "c").join("only"), b"contents").unwrap();
    link_at(&new, "up", base);
    link_at(&new, "hop", links.join("a"));
    link_at(base, "hop", base.join(tree.hop));
    for (name, target) in [("a", tree.a), ("z", tree.z)] {
        let target = target.replace("{F}", tree.from);
        if tree.absolute {
            link_at(&links, name, base.join(target));
        } else {
            link_at(&links, name, format!("../{target}"));
        }
    }
    Options {
        fix: Fix::Remap {
            roots: Roots::check(&base.join(tree.from), &new).unwrap(),
            match_basename: tree.match_basename,
        },
        ..options(&links)
    }
}

/// The text that the system gives for a loop of links, with the number of the
/// error at its end.
fn loop_error() -> String {
    let base = TempDir::new().unwrap();
    let link = link_at(base.path(), "loop", "loop");
    fs::metadata(link).unwrap_err().to_string()
}

#[test]
fn a_dry_run_reports_what_the_real_run_does_in_each_small_tree() {
    let system = loop_error();
    // A dry run gives this error itself for a loop that a planned repair
    // closes, and it has no number to give.
    let planned_text = system.split(" (os error").next().unwrap();
    let trees = trees();
    let mut different = Vec::new();
    for tree in &trees {
        let base = TempDir::new().unwrap();
        let real = build(&base, *tree);
        let planned = run_with(&Options {
            dry_run: true,
            ..real.clone()
        });
        let made = run_with(&real);
        let planned_out = planned
            .out
            .replace("Would fix", "Fixed")
            .replace(&system, planned_text);
        let made_out = made.out.replace(&system, planned_text);
        if planned_out != made_out || planned.summary != made.summary {
            different.push(format!(
                "{tree:?}\n--- dry run: {:?}\n{planned_out}{}--- real run: {:?}\n{made_out}{}",
                planned.summary, planned.err, made.summary, made.err
            ));
        }
    }
    assert!(
        different.is_empty(),
        "{} of {} trees differ, for example:\n{}",
        different.len(),
        trees.len(),
        different[..different.len().min(SHOWN)].join("\n")
    );
}
