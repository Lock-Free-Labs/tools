//! Guard: the CI workflow starts for each event that a merge needs.
//!
//! A GitHub merge queue tests each pull request in a `merge_group` event. A
//! workflow with no such trigger never reports its required checks there, and
//! GitHub then removes each pull request from the queue. Nothing fails in the
//! repository itself, because the omission is an absence.
//!
//! [`missing_triggers`] parses the workflow as YAML, because the `on:` key has
//! three forms: one name, a list of names, and a mapping. A text search also
//! finds a name in a comment, in the name of a job, and in an expression.

use thiserror::Error;
use yaml_rust2::{Yaml, YamlLoader};

/// The CI workflow, relative to the repository root.
pub const WORKFLOW_FILE: &str = ".github/workflows/ci.yml";

/// The key of a workflow that holds its triggers.
const ON: &str = "on";

/// The events that must start the CI workflow: a merge group of the merge
/// queue, a pull request, and a push to `main`.
pub const REQUIRED_TRIGGERS: [&str; 3] = ["merge_group", "pull_request", "push"];

/// The reason why the guard cannot read the triggers of a workflow. A workflow
/// that the guard cannot read is never a clean result.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TriggerError {
    /// The text is not YAML.
    #[error("the workflow is not YAML: {0}. Correct the syntax at that position.")]
    NotYaml(String),
    /// The text does not hold exactly one YAML document.
    #[error(
        "the workflow holds {0} YAML documents. Put exactly one document in the file, with no \
         `---` line between two parts."
    )]
    DocumentCount(usize),
    /// The document is not a mapping, or it has no `on` key.
    #[error(
        "the workflow has no `on:` key at its top level. Add an `on:` block that names each of \
         these events: {}.",
        REQUIRED_TRIGGERS.join(", ")
    )]
    NoTriggers,
    /// The value of `on` is not a name, a list of names, or a mapping of names.
    #[error(
        "the guard cannot read the `on:` block of the workflow: {0}. Write the block as a \
         mapping with one key for each event."
    )]
    UnknownForm(String),
}

/// Each event of [`REQUIRED_TRIGGERS`] that does not start `workflow`, the text
/// of a GitHub Actions workflow.
///
/// # Errors
///
/// Returns a [`TriggerError`] when `workflow` is not one YAML document with an
/// `on` key that the guard can read.
pub fn missing_triggers(workflow: &str) -> Result<Vec<&'static str>, TriggerError> {
    let documents =
        YamlLoader::load_from_str(workflow).map_err(|e| TriggerError::NotYaml(e.to_string()))?;
    let [document] = documents.as_slice() else {
        return Err(TriggerError::DocumentCount(documents.len()));
    };
    let on = document
        .as_hash()
        .and_then(|keys| keys.get(&Yaml::String(ON.to_string())))
        .ok_or(TriggerError::NoTriggers)?;
    let events = events(on)?;
    Ok(REQUIRED_TRIGGERS
        .into_iter()
        .filter(|required| !events.contains(required))
        .collect())
}

/// The names of the events in `on`, the value of the `on` key: one name, a list
/// of names, or a mapping with one key for each event.
fn events(on: &Yaml) -> Result<Vec<&str>, TriggerError> {
    match on {
        Yaml::String(event) => Ok(vec![event.as_str()]),
        Yaml::Array(list) => list.iter().map(|event| name(event, "an item")).collect(),
        Yaml::Hash(keys) => keys.keys().map(|event| name(event, "a key")).collect(),
        other => Err(TriggerError::UnknownForm(format!(
            "its value is not a name, a list, or a mapping: {other:?}"
        ))),
    }
}

/// The name of `event`, which is `place` of the `on:` block.
fn name<'a>(event: &'a Yaml, place: &str) -> Result<&'a str, TriggerError> {
    event
        .as_str()
        .ok_or_else(|| TriggerError::UnknownForm(format!("{place} is not a name: {event:?}")))
}

/// The message that names each event in `missing` and tells the reader how to
/// correct the workflow.
#[must_use]
pub fn remediation(missing: &[&str]) -> String {
    format!(
        "{WORKFLOW_FILE} does not start on: {}.\n\n\
         Add each of these events as a key of the `on:` block. A merge queue tests each pull \
         request in a `merge_group` event, and a workflow that does not start for it never \
         reports its required checks.",
        missing.join(", ")
    )
}
