//! Tests of `repo_guards::ci_triggers`: the CI workflow starts for a merge
//! group, a pull request, and a push.
//!
//! Each fixture is text in memory, thus these tests share no resource.

use std::fs;

use crate::support::repository_root;
use repo_guards::ci_triggers::{
    missing_triggers, remediation, TriggerError, REQUIRED_TRIGGERS, WORKFLOW_FILE,
};

/// The jobs of each fixture. The name of the job is the name of an event on
/// purpose, because a mention is not a trigger.
const JOBS: &str = "jobs:\n  merge_group:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo pull_request push\n";

/// The line of the real workflow that the mutant removes.
const MERGE_GROUP_LINE: &str = "  merge_group:\n";

/// A workflow with `on` as its `on:` block, which starts at the first column.
fn workflow(on: &str) -> String {
    format!("name: CI\n\n{on}\n{JOBS}")
}

/// The missing events of the fixture `text`, which the guard must be able to
/// read.
fn missing(text: &str) -> Vec<&'static str> {
    missing_triggers(text)
        .unwrap_or_else(|e| panic!("the guard must read the fixture: {e}\n{text}"))
}

/// The text of the CI workflow of this repository.
fn real_workflow() -> String {
    fs::read_to_string(repository_root().join(WORKFLOW_FILE))
        .unwrap_or_else(|e| panic!("read {WORKFLOW_FILE}: {e}"))
}

/// The missing events of `text`, which is the real workflow or a mutant of it.
/// A refusal names the file to correct, and it does not print the workflow.
fn missing_in_real(text: &str) -> Vec<&'static str> {
    missing_triggers(text).unwrap_or_else(|e| panic!("{WORKFLOW_FILE}: {e}"))
}

#[test]
fn a_mapping_with_each_event_is_clean() {
    for on in [
        "on:\n  push:\n    branches: [main]\n  pull_request:\n  merge_group:\n  workflow_dispatch:",
        "on:\n  merge_group:\n    types: [checks_requested]\n  pull_request:\n  push:",
        "on: {push: {branches: [main]}, pull_request: null, merge_group: null}",
        "\"on\":\n  push:\n  pull_request:\n  merge_group:",
    ] {
        assert_eq!(missing(&workflow(on)), [""; 0], "{on}");
    }
}

#[test]
fn a_list_with_each_event_is_clean() {
    for on in [
        "on: [push, pull_request, merge_group]",
        "on:\n  - merge_group\n  - push\n  - pull_request\n  - workflow_dispatch",
    ] {
        assert_eq!(missing(&workflow(on)), [""; 0], "{on}");
    }
}

#[test]
fn each_missing_event_of_a_mapping_is_reported() {
    for absent in REQUIRED_TRIGGERS {
        let keys: String = REQUIRED_TRIGGERS
            .iter()
            .filter(|event| **event != absent)
            .map(|event| format!("  {event}:\n"))
            .collect();
        let on = format!("on:\n{keys}  workflow_dispatch:");
        assert_eq!(missing(&workflow(&on)), [absent], "{on}");
    }
}

#[test]
fn each_missing_event_of_a_list_is_reported() {
    for absent in REQUIRED_TRIGGERS {
        let names: Vec<&str> = REQUIRED_TRIGGERS
            .into_iter()
            .filter(|event| *event != absent)
            .collect();
        let on = format!("on: [{}]", names.join(", "));
        assert_eq!(missing(&workflow(&on)), [absent], "{on}");
    }
}

#[test]
fn one_event_name_leaves_the_other_events_missing() {
    assert_eq!(
        missing(&workflow("on: push")),
        ["merge_group", "pull_request"]
    );
    assert_eq!(
        missing(&workflow("on: workflow_dispatch")),
        REQUIRED_TRIGGERS
    );
}

#[test]
fn a_mention_of_an_event_is_not_a_trigger() {
    // The comment, the filter value, the name of the job and the command each
    // name the event. A text search reports this workflow clean.
    for on in [
        "on:\n  push:\n  pull_request:\n  # merge_group:",
        "on:\n  push:\n    branches: [merge_group]\n  pull_request:",
        "on:\n  push:\n  pull_request:\nenv:\n  merge_group: \"1\"",
        "on:\n  push:\n  pull_request:\n    merge_group:",
    ] {
        assert_eq!(missing(&workflow(on)), ["merge_group"], "{on}");
    }
}

#[test]
fn a_workflow_that_the_guard_cannot_read_is_a_refusal() {
    assert!(matches!(
        missing_triggers("on: [push, pull_request\njobs: {"),
        Err(TriggerError::NotYaml(_))
    ));
    assert_eq!(missing_triggers(""), Err(TriggerError::DocumentCount(0)));
    assert_eq!(
        missing_triggers(&format!("{0}---\n{0}", workflow("on: push"))),
        Err(TriggerError::DocumentCount(2))
    );
    for text in [
        "- push\n- pull_request\n",
        "name: CI\njobs: {}\n",
        "merge_group\n",
    ] {
        assert_eq!(
            missing_triggers(text),
            Err(TriggerError::NoTriggers),
            "{text}"
        );
    }
    for on in ["on: 7", "on:", "on: [push, [merge_group]]", "on: {7: null}"] {
        assert!(
            matches!(
                missing_triggers(&workflow(on)),
                Err(TriggerError::UnknownForm(_))
            ),
            "{on}"
        );
    }
}

#[test]
fn each_refusal_and_the_remediation_give_the_next_step() {
    let message = remediation(&["merge_group"]);
    assert!(message.contains("merge_group"), "{message}");
    assert!(message.contains("`on:` block"), "{message}");

    let refusal = missing_triggers("name: CI\n").expect_err("no `on` key is a refusal");
    let refusal = refusal.to_string();
    for event in REQUIRED_TRIGGERS {
        assert!(refusal.contains(event), "{refusal}");
    }
}

/// The audit of this workspace. A GitHub merge queue removes each pull request
/// whose required checks do not report for its merge group.
#[test]
fn the_ci_workflow_of_this_repository_starts_on_each_required_event() {
    let missing = missing_in_real(&real_workflow());
    assert!(missing.is_empty(), "{}", remediation(&missing));
}

/// The mutant: the workflow of this repository with no `merge_group` trigger.
#[test]
fn the_ci_workflow_of_this_repository_fails_with_no_merge_group_trigger() {
    let real = real_workflow();
    let mutant = real.replacen(MERGE_GROUP_LINE, "", 1);
    // The message does not hold the two texts, which are the whole workflow.
    assert!(
        mutant != real,
        "the workflow has no line {MERGE_GROUP_LINE:?} for the mutant to remove"
    );
    assert_eq!(missing_in_real(&mutant), ["merge_group"]);
}
