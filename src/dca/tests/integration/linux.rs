//! `dca` on the real files of a Linux host.

use std::fs;

use serde_json::Value;

use crate::support::{dca, plain};

/// The shortest interval, thus the tests wait only a short time.
const SHORT: [&str; 2] = ["--interval", "250ms"];

/// Each entry of [`blockdev::PATH`] of this host, sorted, and if it is in the default
/// list: it has a `device` link, and no other entry is an NVMe multipath path to
/// it.
fn devices_of_this_host() -> Vec<(String, bool)> {
    let mut entries: Vec<(String, bool)> = fs::read_dir(blockdev::PATH)
        .expect("the list of the devices")
        .map(|entry| {
            let entry = entry.expect("a device");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, entry.path().join("device").exists())
        })
        .collect();
    entries.sort();
    entries
        .iter()
        .map(|(name, linked)| {
            let has_path = name.rsplit_once('n').is_some_and(|(subsystem, namespace)| {
                let start = format!("{subsystem}c");
                let end = format!("n{namespace}");
                entries
                    .iter()
                    .any(|(other, _)| other.starts_with(&start) && other.ends_with(&end))
            });
            (name.clone(), *linked && !has_path)
        })
        .collect()
}

/// The name of a device for a test that does not examine the default list: the
/// first physical disk, and if the host has none, the first other entry. Such a
/// test then passes on a host with no physical disk too. A physical disk comes
/// first, because a different process can remove a `loop` or a `dm` device before
/// `dca` reads it.
pub fn one_device() -> String {
    let mut host = devices_of_this_host();
    // The sort is stable and `false` comes first, thus a physical disk leads.
    host.sort_by_key(|(_, physical)| !physical);
    let (name, _) = host
        .into_iter()
        .next()
        .expect("this host has no block device, thus the test has none to give to dca");
    name
}

/// The JSON report of a run with `arguments`.
fn json_report(arguments: &[&str]) -> Value {
    let output = dca(&[&SHORT[..], &["--format", "json"], arguments].concat());
    let error = plain(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(error.is_empty(), "{error}");
    serde_json::from_slice(&output.stdout).expect("one JSON object")
}

/// The count at `key` of `report`.
fn count(report: &Value, key: &str) -> u64 {
    report[key]
        .as_u64()
        .unwrap_or_else(|| panic!("{key} is not a count in {report}"))
}

/// The keys of the object `value`, sorted.
fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

/// The devices of `report`.
fn devices(report: &Value) -> &[Value] {
    report["devices"].as_array().expect("a list of devices")
}

#[test]
fn the_json_report_has_each_key_and_its_values_agree() {
    let report = json_report(&["--device", &one_device()]);
    assert_eq!(
        keys(&report),
        [
            "background_limit_bytes",
            "backlog_bytes",
            "backlog_trend",
            "devices",
            "dirty_bytes",
            "drain_seconds",
            "freerun_ceiling_bytes",
            "hard_limit_bytes",
            "read_bytes_per_second",
            "seconds_until_writes_resume",
            "state",
            "trend_drain_seconds",
            "write_bytes_per_second",
            "writeback_bytes",
            "writers_wait",
        ]
    );
    let backlog = count(&report, "backlog_bytes");
    let write_rate = count(&report, "write_bytes_per_second");
    let background = count(&report, "background_limit_bytes");
    let ceiling = count(&report, "freerun_ceiling_bytes");
    let hard = count(&report, "hard_limit_bytes");
    assert_eq!(
        backlog,
        count(&report, "dirty_bytes") + count(&report, "writeback_bytes")
    );
    assert!(background > 0, "{report}");
    assert!(background <= ceiling && ceiling <= hard, "{report}");
    assert_eq!(report["writers_wait"], backlog > ceiling, "{report}");

    let state = match (backlog, write_rate) {
        (0, _) => "clear",
        (_, 1..) => "draining",
        (_, 0) if backlog <= background => "held",
        (_, 0) => "stalled",
    };
    assert_eq!(report["state"], state, "{report}");
    assert_eq!(
        report["drain_seconds"].is_null(),
        ["held", "stalled"].contains(&state),
        "{report}"
    );
    assert_eq!(
        report["trend_drain_seconds"].is_null(),
        report["backlog_trend"] != "falling",
        "{report}"
    );
}

#[test]
fn the_default_report_holds_each_physical_disk_and_their_sum() {
    let host = devices_of_this_host();
    let disks: Vec<&str> = host
        .iter()
        .filter(|(_, physical)| *physical)
        .map(|(name, _)| name.as_str())
        .collect();
    // A virtual machine or a sandbox can have no physical disk. The default list
    // is then empty, and `dca` says so.
    if disks.is_empty() {
        let output = dca(&SHORT);
        let error = plain(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{error}");
        assert!(error.contains("thus dca finds no physical disk"), "{error}");
        return;
    }
    let report = json_report(&[]);
    let names: Vec<&str> = devices(&report)
        .iter()
        .map(|device| device["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(names, disks);

    for key in ["read_bytes_per_second", "write_bytes_per_second"] {
        let sum: u64 = devices(&report)
            .iter()
            .map(|device| count(device, key))
            .sum();
        assert_eq!(count(&report, key), sum, "{report}");
    }
    for device in devices(&report) {
        assert_eq!(
            keys(device),
            [
                "inflight_reads",
                "inflight_writes",
                "name",
                "read_bytes_per_second",
                "write_bytes_per_second",
            ]
        );
    }
}

#[test]
fn a_device_that_is_picked_two_times_is_in_the_report_one_time() {
    let name = one_device();
    let report = json_report(&["--device", &name, "--device", &name]);
    let devices = devices(&report);
    assert_eq!(devices.len(), 1, "{report}");
    assert_eq!(devices[0]["name"], name.as_str());
}

#[test]
fn an_unknown_device_is_a_usage_error_that_lists_the_devices() {
    let output = dca(&["--device", "no-such-disk"]);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(output.stdout.is_empty());
    assert!(
        error.contains(&format!("{} has no device `no-such-disk`", blockdev::PATH)),
        "{error}"
    );
    let list = error
        .lines()
        .find_map(|line| line.strip_prefix("Use one of these names: "))
        .unwrap_or_else(|| panic!("no list of the devices in {error}"));
    let listed: Vec<&str> = list.split(", ").collect();
    // A `loop` device can appear between the two reads of the list, but a physical
    // disk stays.
    for (name, physical) in devices_of_this_host() {
        assert!(
            !physical || listed.contains(&name.as_str()),
            "no {name} in {error}"
        );
    }
    assert!(error.contains("Usage: dca"), "{error}");
}

#[test]
fn the_text_report_has_one_value_on_each_line() {
    let name = one_device();
    let output = dca(&[&SHORT[..], &["--device", &name]].concat());
    let error = plain(&output.stderr);
    assert!(output.status.success(), "{error}");
    let text = String::from_utf8(output.stdout).expect("UTF-8");
    let mut lines = text.lines();
    for label in [
        "State",
        "Dirty pages",
        "Writeback pages",
        "Backlog",
        "Background limit",
        "Freerun ceiling",
        "Hard limit",
        "Write rate",
        "Read rate",
        "Time to drain",
        "Trend",
    ] {
        let line = lines.next().unwrap_or_default();
        let value = line.strip_prefix(label).unwrap_or_default();
        assert!(
            value.starts_with("  ") && !value.trim().is_empty(),
            "no value for {label} in {text}"
        );
    }
    assert!(text.contains(&format!("\n{name} write rate ")), "{text}");
}

/// A reader that stops early, for example `dca | head -1`, is not a failure.
#[test]
fn a_closed_pipe_is_not_an_error() {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let output = childenv::fixture_command(env!("CARGO_BIN_EXE_dca"))
        .args(SHORT)
        .args(["--device", &one_device()])
        .stdout(writer)
        .output()
        .expect("dca starts");
    let error = plain(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(error.is_empty(), "{error}");
}

#[test]
fn an_output_that_takes_no_data_is_an_error() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("the device that is always full");
    let output = childenv::fixture_command(env!("CARGO_BIN_EXE_dca"))
        .args(SHORT)
        .args(["--device", &one_device()])
        .stdout(full)
        .output()
        .expect("dca starts");
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    assert!(
        error.starts_with("dca: cannot write the report to standard output: "),
        "{error}"
    );
    assert!(error.contains("\n\nMake sure that the target"), "{error}");
}
