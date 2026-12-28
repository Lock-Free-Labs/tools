//! `--sort` and `--reverse`, from the command line to the two output streams.

use crate::support::{ufa, Controller, Run};

/// The site that each command names, so no command asks for the sites first.
const SITE: &str = "00000000-0000-0000-0000-0000000000aa";

/// The id of the first item of each list.
const FIRST: &str = "00000000-0000-0000-0000-000000000001";

/// The id of the second item of each list.
const SECOND: &str = "00000000-0000-0000-0000-000000000002";

/// The exit status of a command line that `ufa` cannot use.
const USAGE_ERROR: i32 = 2;

/// Each command that sorts, as an error names it.
const SORTING_COMMANDS: [&str; 6] = [
    "ufa sites",
    "ufa devices list",
    "ufa devices stats --all",
    "ufa clients list",
    "ufa vouchers list",
    "ufa cloud hosts",
];

/// One page that holds the whole of a collection of two items.
fn page(first: &str, second: &str) -> String {
    format!(
        r#"{{"offset":0,"limit":25,"count":2,"totalCount":2,"data":[
            {{"id":"{FIRST}",{first}}},{{"id":"{SECOND}",{second}}}]}}"#
    )
}

/// A controller whose lists each hold two items, `one` and then `two`.
///
/// `two` has the smaller value in the column that each case below sorts by, and
/// text order puts that value after the value of `one`.
fn controller() -> Controller {
    let device = |name: &str, address: &str| {
        format!(
            r#""name":"{name}","model":"m","macAddress":"00:11:22:33:44:55","ipAddress":"{address}",
               "state":"ONLINE","features":[],"interfaces":[]"#
        )
    };
    let client = |name: &str, time: &str| {
        format!(
            r#""type":"VPN","name":"{name}","connectedAt":"{time}","access":{{"type":"DEFAULT"}}"#
        )
    };
    let voucher = |name: &str, limit: u32| {
        format!(
            r#""name":"{name}","code":"1","timeLimitMinutes":1,"authorizedGuestLimit":{limit},
               "authorizedGuestCount":0,"expired":false,"createdAt":"2026-01-01T00:00:00Z""#
        )
    };
    let statistics = |cpu: f64| format!(r#"{{"cpuUtilizationPct":{cpu:?},"interfaces":{{}}}}"#);

    Controller::start(vec![
        // The statistics have the longer path, so they come first.
        (
            "/devices/00000000-0000-0000-0000-000000000001/statistics",
            statistics(12.0),
        ),
        (
            "/devices/00000000-0000-0000-0000-000000000002/statistics",
            statistics(9.5),
        ),
        (
            "/devices?",
            page(&device("one", "10.0.0.10"), &device("two", "10.0.0.9")),
        ),
        (
            "/clients?",
            page(
                &client("one", "2026-01-01T00:00:00-05:00"),
                &client("two", "2026-01-01T01:00:00Z"),
            ),
        ),
        (
            "/hotspot/vouchers?",
            page(&voucher("one", 10), &voucher("two", 9)),
        ),
        (
            "/sites?",
            page(
                r#""name":"one","internalReference":"Z""#,
                r#""name":"two","internalReference":"b""#,
            ),
        ),
    ])
}

/// Which of the items `one` and `two` a document shows first.
fn first_item(run: &Run) -> &'static str {
    let place = |name: &str| {
        run.stdout
            .find(name)
            .unwrap_or_else(|| panic!("the document must hold {name}, got {run:?}"))
    };
    if place("one") < place("two") {
        "one"
    } else {
        "two"
    }
}

/// Each command that lists the items of a controller, with a column of values.
fn lists() -> [(Vec<&'static str>, &'static str); 5] {
    [
        (vec!["sites"], "internal reference"),
        (vec!["devices", "--site-id", SITE, "list"], "ip-address"),
        (
            vec!["devices", "--site-id", SITE, "stats", "--all"],
            "cpu %",
        ),
        (vec!["clients", "--site-id", SITE, "list"], "connected at"),
        (vec!["vouchers", "--site-id", SITE, "list"], "Guest Limit"),
    ]
}

/// Each list command sorts by the value of a column, in both directions, and
/// the table and the JSON document have the same order.
#[test]
fn each_list_command_sorts_its_table_and_its_json_document() {
    let controller = controller();
    let mut failures = Vec::new();

    for (command, column) in lists() {
        let marked = format!("-{column}");
        for format in ["table", "json"] {
            for (flags, expected) in [
                (vec![], "one"),
                (vec!["--sort", column], "two"),
                (vec!["--sort", column, "--reverse"], "one"),
                (vec!["--sort", &marked], "one"),
                (vec!["--sort", &marked, "--reverse"], "two"),
            ] {
                let arguments = [&command[..], &["--output", format], &flags].concat();

                let run = ufa(Some(&controller), &arguments);

                if run.status != Some(0) {
                    failures.push(format!("ufa {arguments:?}: {}", run.stderr));
                } else if first_item(&run) != expected {
                    failures.push(format!("ufa {arguments:?}: {expected} must be first"));
                }
            }
        }
    }

    assert!(failures.is_empty(), "failed runs: {failures:#?}");
}

/// The flags are global, so each position on the command line gives the same
/// order.
#[test]
fn the_flags_work_before_and_after_the_command() {
    let controller = controller();

    for arguments in [
        [
            "--sort",
            "-ip address",
            "--reverse",
            "devices",
            "--site-id",
            SITE,
            "list",
        ],
        [
            "--reverse",
            "devices",
            "--site-id",
            SITE,
            "list",
            "--sort",
            "-ip address",
        ],
        [
            "--sort",
            "-ip address",
            "devices",
            "--site-id",
            SITE,
            "list",
            "--reverse",
        ],
        [
            "devices",
            "--sort",
            "-ip address",
            "--site-id",
            SITE,
            "list",
            "--reverse",
        ],
        [
            "devices",
            "--reverse",
            "--site-id",
            SITE,
            "list",
            "--sort",
            "-ip address",
        ],
    ] {
        let run = ufa(Some(&controller), &arguments);

        assert_eq!(run.status, Some(0), "ufa {arguments:?}: {}", run.stderr);
        assert_eq!(first_item(&run), "two", "ufa {arguments:?}");
    }
}

/// Assert that `ufa` refused a command line before it did any work.
///
/// The run has no URL and no key. So an error that says that one is missing
/// proves that the check came too late.
fn assert_refused(arguments: &[&str], parts: &[&str]) {
    let run = ufa(None, arguments);

    assert_eq!(run.status, Some(USAGE_ERROR), "ufa {arguments:?}: {run:?}");
    assert_eq!(run.stdout, "", "ufa {arguments:?} must give no document");
    for part in parts {
        assert!(
            run.stderr.contains(part),
            "ufa {arguments:?} must say {part:?}, got:\n{}",
            run.stderr
        );
    }
}

/// The error for a wrong name gives the columns of the command, and no other
/// command has the same list.
#[test]
fn an_unknown_column_gives_the_columns_of_the_command() {
    for (command, columns) in [
        (&["sites"][..], "ID, Name, Internal Reference."),
        (
            &["devices", "list"],
            "ID, Name, Model, MAC Address, IP Address, State.",
        ),
        (
            &["devices", "stats", "--all"],
            "Name, Model, Uptime, CPU %, Memory %, Load Avg (1m), TX Rate, RX Rate.",
        ),
        (
            &["clients", "list"],
            "ID, Name, Type, IP Address, MAC Address, Connected At.",
        ),
        (
            &["vouchers", "list"],
            "ID, Name, Code, Time Limit (min), Guest Limit, Guest Count, Expired, Created At.",
        ),
        (
            &["cloud", "hosts"],
            "ID, Name, Model, Firmware, IP Address, Type, Owner, Last Seen.",
        ),
    ] {
        assert_refused(
            &[command, &["--sort", "name,colour"]].concat(),
            &["`colour`", columns],
        );
    }
}

/// A command that shows no list to sort refuses both flags, and the error
/// names each command that sorts.
#[test]
fn a_command_that_does_not_sort_names_the_commands_that_do() {
    for command in [
        &["info"][..],
        &["config", "path"],
        &["devices", "get", FIRST],
        &["devices", "stats"],
        &["devices", "stats", FIRST],
        &[
            "vouchers",
            "delete-filtered",
            "--filter",
            "expired.eq(true)",
        ],
        &["cloud", "host", "an-id"],
    ] {
        for flags in [&["--sort", "name"][..], &["--reverse"]] {
            assert_refused(&[command, flags].concat(), &SORTING_COMMANDS);
        }
    }
}

/// `--reverse` alone has nothing to reverse.
#[test]
fn reverse_with_no_sort_is_refused() {
    for command in [&["sites"][..], &["cloud", "hosts"]] {
        assert_refused(
            &[command, &["--reverse"]].concat(),
            &["`--reverse`", "`--sort`", "--sort name --reverse"],
        );
    }
}
