//! The one way a list command orders its items.
//!
//! The UniFi API has no parameter for the order of a listing, so `--sort` and
//! `--reverse` order the items that `ufa` fetched. A command gives its columns
//! once, through [`Sortable`]: the name of each column, and the value of an
//! item in that column. Everything else is in this module: the read of the
//! flags, the order of values of one type, the chain of keys, the place of a
//! blank, and the errors.
//!
//! A sort reads the items, not the rows of the table. A row holds text for a
//! person, and text puts `12.0%` before `9.5%` and `10.0.0.10` before
//! `10.0.0.9`.

use std::cmp::Ordering;

use anyhow::Result;
use tabled::Tabled;

/// The flags that order a listing.
///
/// Both flags are global, so clap takes them before and after each
/// subcommand. A command that has no order refuses them.
//
// This comment is not a doc comment, because clap prints a doc comment in the
// help. `requires = "sort"` is not on `--reverse`: clap checks that rule for
// each subcommand on its own, before it copies the global flags, so it refuses
// `ufa --sort name sites --reverse`. `SortArgs::plan` holds the rule instead.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct SortArgs {
    /// Sort a list by these columns, for example "state,name" or "-cpu,name"
    #[clap(
        long,
        global = true,
        value_name = "COLUMNS",
        allow_hyphen_values = true
    )]
    sort: Option<String>,

    /// Reverse the order that --sort gives
    #[clap(long, global = true)]
    reverse: bool,
}

impl SortArgs {
    /// Whether the user gave one of the two flags.
    pub fn is_given(&self) -> bool {
        self.sort.is_some() || self.reverse
    }

    /// Read the flags as an order for items of type `T`.
    ///
    /// # Returns
    ///
    /// The order that the flags name. When the user gave no flag, it is the
    /// order of the API.
    ///
    /// # Errors
    ///
    /// Returns an error if a name is not the name of a column of `T`, if a
    /// name is empty, or if the user gave `--reverse` with no `--sort`.
    pub fn plan<T: Sortable>(&self) -> Result<SortPlan<T>> {
        Ok(SortPlan::default())
    }
}

/// An item of a listing that a user can sort.
pub trait Sortable: Sized + 'static {
    /// How one of these is shown in the table.
    type Row: Tabled;

    /// Each column of the table, in the order of the table.
    ///
    /// The names are the headers of [`Sortable::Row`]. [`column_drift`]
    /// compares the two.
    const COLUMNS: &'static [Column<Self>];
}

/// One column that a user can sort by.
pub struct Column<T> {
    /// The header of the column, as the table shows it.
    name: &'static str,
    /// Reads the value of one item in this column.
    key: fn(&T) -> SortKey,
}

impl<T> Column<T> {
    /// A column with the header `name`.
    ///
    /// # Arguments
    ///
    /// * `name` - The header of the column, as the table shows it.
    /// * `key` - Reads the value of one item in this column.
    ///
    /// # Returns
    ///
    /// The column.
    pub const fn new(name: &'static str, key: fn(&T) -> SortKey) -> Self {
        Self { name, key }
    }
}

/// Find a difference between the columns of `T` and the headers of its table.
///
/// A user gives `--sort` the name that the table shows, so the two lists must
/// be the same list.
///
/// # Returns
///
/// A sentence that gives both lists, or `None` when they agree.
fn column_drift<T: Sortable>() -> Option<String> {
    None
}

/// Which end of a column comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Ascending,
    Descending,
}

/// An order for items of type `T`.
pub struct SortPlan<T> {
    /// The keys, the most important one first.
    keys: Vec<PlannedKey<T>>,
}

/// One key of a [`SortPlan`].
struct PlannedKey<T> {
    /// Reads the value of one item.
    read: fn(&T) -> SortKey,
    /// Which end comes first.
    direction: Direction,
}

impl<T> Default for SortPlan<T> {
    /// The order of the API.
    fn default() -> Self {
        Self { keys: Vec::new() }
    }
}

impl<T> SortPlan<T> {
    /// Put `items` in this order.
    ///
    /// The sort is stable: two items that are equal in each key keep the
    /// order of the API.
    ///
    /// # Arguments
    ///
    /// * `items` - The items, in the order of the API.
    ///
    /// # Returns
    ///
    /// The same items, in this order.
    pub fn apply(&self, items: Vec<T>) -> Vec<T> {
        items
    }
}

/// The value of one item in one column.
///
/// Each constructor reads one type of value. A value that is absent or blank
/// is missing, and a missing value sorts last in both directions, so nobody
/// reads it as the smallest one.
#[derive(Debug, Clone)]
pub struct SortKey;

impl SortKey {
    /// Text, with no regard to case.
    pub fn text<'a>(_text: impl Into<Option<&'a str>>) -> Self {
        Self
    }

    /// A whole number, such as a count, a number of seconds or a data rate.
    pub fn count(_count: impl Into<Option<u64>>) -> Self {
        Self
    }

    /// A number that can have a fraction, such as a percentage.
    pub fn figure(_figure: impl Into<Option<f64>>) -> Self {
        Self
    }

    /// A yes or a no. A no comes before a yes.
    pub fn flag(_flag: bool) -> Self {
        Self
    }

    /// A network address. Each IPv4 address comes before each IPv6 address.
    pub fn address<'a>(_address: impl Into<Option<&'a str>>) -> Self {
        Self
    }

    /// An RFC 3339 time.
    pub fn time<'a>(_time: impl Into<Option<&'a str>>) -> Self {
        Self
    }

    /// A version, such as `4.0.6`. Each number in it sorts as a number.
    pub fn version<'a>(_version: impl Into<Option<&'a str>>) -> Self {
        Self
    }

    /// Compare two values of one column.
    ///
    /// # Arguments
    ///
    /// * `other` - The value of the other item.
    /// * `direction` - Which end of the column comes first.
    ///
    /// # Returns
    ///
    /// The order of the two items in this column.
    fn compare(&self, _other: &Self, _direction: Direction) -> Ordering {
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sort labelled values in both directions, and read the labels back.
    ///
    /// # Returns
    ///
    /// The labels in ascending order, then the labels in descending order.
    fn both_ways(values: &[(&'static str, SortKey)]) -> (Vec<&'static str>, Vec<&'static str>) {
        let in_direction = |direction| {
            let mut sorted: Vec<&(&'static str, SortKey)> = values.iter().collect();
            sorted.sort_by(|a, b| a.1.compare(&b.1, direction));
            sorted.iter().map(|(label, _)| *label).collect()
        };
        (
            in_direction(Direction::Ascending),
            in_direction(Direction::Descending),
        )
    }

    /// Assert that a constructor puts `ascending` in that order, and in the
    /// opposite order when the direction is descending.
    ///
    /// The values go in backwards, so an order that does nothing fails.
    fn assert_order(ascending: &[&'static str], key: impl Fn(&'static str) -> SortKey) {
        let values: Vec<(&'static str, SortKey)> = ascending
            .iter()
            .rev()
            .map(|label| (*label, key(label)))
            .collect();
        let mut descending = ascending.to_vec();
        descending.reverse();

        // The descending order gets the ascending input, for the same reason.
        let (up, _) = both_ways(&values);
        assert_eq!(up, ascending);
        let forwards: Vec<(&'static str, SortKey)> = values.into_iter().rev().collect();
        let (_, down) = both_ways(&forwards);
        assert_eq!(down, descending);
    }

    /// Read a test label as a number.
    fn number<N: std::str::FromStr>(label: &str) -> N {
        label
            .parse()
            .unwrap_or_else(|_| panic!("{label} must be a number"))
    }

    #[test]
    fn a_count_sorts_by_its_value() {
        assert_order(&["9", "10", "100"], |label| {
            SortKey::count(number::<u64>(label))
        });
    }

    #[test]
    fn a_figure_sorts_by_its_value() {
        assert_order(&["9.5", "12.0", "100.0"], |label| {
            SortKey::figure(number::<f64>(label))
        });
    }

    #[test]
    fn a_no_sorts_before_a_yes() {
        assert_order(&["false", "true"], |label| SortKey::flag(label == "true"));
    }

    #[test]
    fn text_sorts_with_no_regard_to_case() {
        assert_order(&["alpha", "Beta", "gamma"], SortKey::text);
        assert_eq!(
            SortKey::text("AP").compare(&SortKey::text("ap"), Direction::Ascending),
            Ordering::Equal
        );
    }

    /// Text order puts `10.0.0.10` before `10.0.0.9`.
    #[test]
    fn an_address_sorts_by_its_value() {
        assert_order(
            &["9.255.0.1", "10.0.0.9", "10.0.0.10", "fe80::9", "fe80::10"],
            SortKey::address,
        );
    }

    /// Text order fails on an offset from UTC and on a fraction of a second.
    #[test]
    fn a_time_sorts_by_its_instant() {
        assert_order(
            &[
                "2026-01-02T01:00:00+05:00",
                "2026-01-02T00:00:00Z",
                "2026-01-02T00:00:00.5Z",
                "2026-01-01T23:00:00-05:00",
            ],
            SortKey::time,
        );
    }

    /// Text order puts `4.0.10` before `4.0.6`.
    #[test]
    fn a_version_sorts_each_number_by_its_value() {
        assert_order(
            &["3.2.9", "4.0.6", "4.0.10", "4.0.10.1", "10.0.0"],
            SortKey::version,
        );
    }

    /// A run of digits that no integer type holds must not cause a panic.
    #[test]
    fn a_version_takes_a_number_of_any_length() {
        assert_order(
            &["1.2", "1.99999999999999999999999999999999999999999999"],
            SortKey::version,
        );
        assert_eq!(
            SortKey::version("4.0").compare(&SortKey::version("4.00"), Direction::Ascending),
            Ordering::Equal,
            "a zero at the start of a number does not change the number"
        );
    }

    /// A blank must never read as the smallest value, so it is last in both
    /// directions.
    #[test]
    fn a_missing_value_sorts_last_in_both_directions() {
        for (kind, blank, small, large) in [
            (
                "count",
                SortKey::count(None),
                SortKey::count(1),
                SortKey::count(2),
            ),
            (
                "figure",
                SortKey::figure(None),
                SortKey::figure(1.0),
                SortKey::figure(2.0),
            ),
            (
                "absent text",
                SortKey::text(None),
                SortKey::text("a"),
                SortKey::text("b"),
            ),
            (
                "empty text",
                SortKey::text(" "),
                SortKey::text("a"),
                SortKey::text("b"),
            ),
            (
                "address",
                SortKey::address(""),
                SortKey::address("10.0.0.1"),
                SortKey::address("10.0.0.2"),
            ),
            (
                "time",
                SortKey::time(""),
                SortKey::time("2026-01-01T00:00:00Z"),
                SortKey::time("2026-01-02T00:00:00Z"),
            ),
            (
                "version",
                SortKey::version(None),
                SortKey::version("1"),
                SortKey::version("2"),
            ),
        ] {
            let values = [("blank", blank), ("large", large), ("small", small)];

            let (up, down) = both_ways(&values);

            assert_eq!(up, ["small", "large", "blank"], "{kind}, ascending");
            assert_eq!(down, ["large", "small", "blank"], "{kind}, descending");
        }
    }

    /// Text in a column of times is not a time, and it is not a blank. It
    /// has a place of its own, so an unexpected format moves no other row.
    #[test]
    fn a_value_that_does_not_parse_sorts_after_the_others_and_before_a_blank() {
        for (kind, blank, unreadable, readable) in [
            (
                "time",
                SortKey::time(None),
                SortKey::time("yesterday"),
                SortKey::time("2026-01-01T00:00:00Z"),
            ),
            (
                "address",
                SortKey::address(None),
                SortKey::address("0-not-an-address"),
                SortKey::address("10.0.0.1"),
            ),
        ] {
            let values = [
                ("blank", blank),
                ("unreadable", unreadable),
                ("readable", readable),
            ];

            let (up, down) = both_ways(&values);

            let expected = ["readable", "unreadable", "blank"];
            assert_eq!(up, expected, "{kind}, ascending");
            assert_eq!(down, expected, "{kind}, descending");
        }
    }

    /// An item of a stand-in listing.
    #[derive(Debug, Clone)]
    struct Probe {
        name: &'static str,
        state: &'static str,
        load: Option<f64>,
    }

    /// How a [`Probe`] is shown.
    #[derive(Tabled)]
    struct ProbeRow {
        #[tabled(rename = "Name")]
        name: String,
        #[tabled(rename = "Device State")]
        state: String,
        #[tabled(rename = "Load Avg (1m)")]
        load: String,
    }

    impl Sortable for Probe {
        type Row = ProbeRow;
        const COLUMNS: &'static [Column<Self>] = &[
            Column::new("Name", |probe| SortKey::text(probe.name)),
            Column::new("Device State", |probe| SortKey::text(probe.state)),
            Column::new("Load Avg (1m)", |probe| SortKey::figure(probe.load)),
        ];
    }

    /// Four probes. Two share a state, and one has no load.
    fn probes() -> Vec<Probe> {
        [
            ("d", "online", Some(12.0)),
            ("b", "offline", None),
            ("c", "online", Some(9.5)),
            ("a", "updating", Some(100.0)),
        ]
        .into_iter()
        .map(|(name, state, load)| Probe { name, state, load })
        .collect()
    }

    /// The flags `--sort <sort>` and, when `reverse` is true, `--reverse`.
    fn flags(sort: &str, reverse: bool) -> SortArgs {
        SortArgs {
            sort: Some(sort.to_string()),
            reverse,
        }
    }

    /// The names of the probes, one letter each, in the order of the flags.
    fn order(sort: &SortArgs) -> String {
        let plan = sort
            .plan::<Probe>()
            .unwrap_or_else(|error| panic!("{sort:?} must be an order: {error:#}"));
        plan.apply(probes())
            .iter()
            .map(|probe| probe.name)
            .collect()
    }

    /// The error of flags that must give no order.
    fn refusal(sort: &SortArgs) -> String {
        match sort.plan::<Probe>() {
            Ok(_) => panic!("{sort:?} must give an error"),
            Err(error) => format!("{error:#}"),
        }
    }

    #[test]
    fn no_flag_keeps_the_order_of_the_api() {
        assert!(!SortArgs::default().is_given());
        assert_eq!(order(&SortArgs::default()), "dbca");
    }

    #[test]
    fn one_column_sorts_in_ascending_order() {
        assert_eq!(order(&flags("name", false)), "abcd");
    }

    #[test]
    fn a_minus_reverses_one_key() {
        assert_eq!(order(&flags("-name", false)), "dcba");
        // `d` and `c` share a state, so the second key orders them.
        assert_eq!(order(&flags("-device state,name", false)), "acdb");
        assert_eq!(order(&flags("device state,-name", false)), "bdca");
    }

    #[test]
    fn a_second_key_orders_the_items_that_are_equal_in_the_first() {
        assert_eq!(order(&flags("device state,name", false)), "bcda");
        assert_eq!(order(&flags(" device state , load avg 1m ", false)), "bcda");
    }

    /// `--reverse` comes after `--sort`: it changes the direction of each
    /// key, and a key with a minus gets its ascending order back.
    #[test]
    fn reverse_changes_the_direction_of_each_key() {
        assert_eq!(order(&flags("device state,name", true)), "adcb");
        assert_eq!(order(&flags("-device state,name", true)), "bdca");
    }

    /// `d` comes before `c` in the API order, and the two share a state. A
    /// sort that reverses the finished list puts `c` first.
    #[test]
    fn equal_items_keep_the_order_of_the_api_in_both_directions() {
        assert_eq!(order(&flags("device state", false)), "bdca");
        assert_eq!(order(&flags("device state", true)), "adcb");
        assert_eq!(order(&flags("-device state", false)), "adcb");
    }

    #[test]
    fn a_blank_is_last_with_and_without_reverse() {
        assert_eq!(order(&flags("load avg 1m", false)), "cdab");
        assert_eq!(order(&flags("load avg 1m", true)), "adcb");
        assert_eq!(order(&flags("-load avg 1m", false)), "adcb");
    }

    /// A user reads the name in the header of the table, and a shell makes
    /// spaces and parentheses a nuisance.
    #[test]
    fn case_and_separators_do_not_matter_in_a_column_name() {
        for name in [
            "Load Avg (1m)",
            "load avg (1m)",
            "LOAD-AVG-1M",
            "load_avg_1m",
            "loadavg1m",
        ] {
            assert_eq!(order(&flags(name, false)), "cdab", "--sort {name:?}");
            assert_eq!(
                order(&flags(&format!("-{name}"), false)),
                "adcb",
                "--sort \"-{name}\""
            );
        }
    }

    /// The error must give the name that is wrong, and each name that is right.
    #[test]
    fn an_unknown_column_gives_the_columns_of_the_command() {
        for sort in ["name,uptime", "-uptime", "uptime"] {
            let error = refusal(&flags(sort, false));

            assert!(error.contains("`uptime`"), "--sort {sort}: {error}");
            assert!(
                error.contains("Name, Device State, Load Avg (1m)"),
                "--sort {sort}: {error}"
            );
        }
    }

    /// `ufa sites --sort --name` gives clap the text `--name` as the value of
    /// `--sort`. That is a flag in the wrong place, not a column in the
    /// opposite order.
    #[test]
    fn a_flag_is_not_a_column() {
        let error = refusal(&flags("--name", false));

        assert!(error.contains("`--name`"), "{error}");
        assert!(error.contains("Device State"), "{error}");
    }

    #[test]
    fn an_empty_column_name_is_refused() {
        for sort in ["", " ", "name,", ",name", "-", "name,,device state"] {
            let error = refusal(&flags(sort, false));

            assert!(error.contains("empty"), "--sort {sort:?}: {error}");
            assert!(error.contains("Device State"), "--sort {sort:?}: {error}");
        }
    }

    #[test]
    fn reverse_with_no_sort_is_refused() {
        let error = refusal(&SortArgs {
            sort: None,
            reverse: true,
        });

        assert!(error.contains("--reverse"), "{error}");
        assert!(error.contains("--sort"), "{error}");
    }

    /// A listing whose table got a new header, and whose columns did not.
    struct Renamed;

    #[derive(Tabled)]
    struct RenamedRow {
        #[tabled(rename = "Label")]
        name: String,
    }

    impl Sortable for Renamed {
        type Row = RenamedRow;
        const COLUMNS: &'static [Column<Self>] =
            &[Column::new("Name", |_| SortKey::text("a name"))];
    }

    /// The check of the names can fail, and it can pass.
    #[test]
    fn a_header_that_changed_on_its_own_is_found() {
        assert_eq!(column_drift::<Probe>(), None);

        let drift = column_drift::<Renamed>().expect("the header changed and the column did not");
        assert!(drift.contains("Label"), "{drift}");
        assert!(drift.contains("Name"), "{drift}");
    }

    /// Each order starts with the check of the names, so a new listing cannot
    /// miss it.
    #[test]
    #[should_panic(expected = "Label")]
    fn a_debug_build_refuses_an_order_for_a_table_with_other_headers() {
        let _ = SortArgs::default().plan::<Renamed>();
    }
}
