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
use std::net::IpAddr;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use tabled::Tabled;

/// What divides two keys in the value of `--sort`.
const KEY_SEPARATOR: char = ',';

/// What comes before the name of a column to reverse that one key.
const DESCENDING_MARK: char = '-';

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
    /// Sort a list by the names of its columns, for example "state,name". A "-"
    /// before a name reverses that column. The sort orders only the items that
    /// the command reads, so add --all to sort a whole collection
    #[clap(
        long,
        global = true,
        value_name = "COLUMNS",
        allow_hyphen_values = true
    )]
    sort: Option<String>,

    /// Reverse the whole order that --sort gives. A blank value, such as N/A or
    /// unlimited, stays last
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
    ///
    /// # Panics
    ///
    /// A debug build panics if the columns of `T` are not the headers of its
    /// table. Each order starts here, so the tests of a new listing find the
    /// difference with no test of their own for it.
    pub fn plan<T: Sortable>(&self) -> Result<SortPlan<T>> {
        debug_assert_eq!(column_drift::<T>(), None);

        let Some(sort) = &self.sort else {
            if self.reverse {
                bail!(
                    "`--reverse` reverses the order that `--sort` gives, and there is no \
                     `--sort`. Name a column too, for example `--sort name --reverse`."
                );
            }
            return Ok(SortPlan::default());
        };

        let keys = sort
            .split(KEY_SEPARATOR)
            .map(|key| planned_key(key.trim(), self.reverse))
            .collect::<Result<_>>()?;

        Ok(SortPlan { keys })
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

/// Read one key of the value of `--sort`.
///
/// # Arguments
///
/// * `text` - The key as the user wrote it, with no blank at either end.
/// * `reverse` - Whether the user gave `--reverse`.
///
/// # Returns
///
/// The column that the key names, and its direction.
///
/// # Errors
///
/// Returns an error if the key names no column, or not a column of `T`. The
/// error gives each column of `T`.
fn planned_key<T: Sortable>(text: &str, reverse: bool) -> Result<PlannedKey<T>> {
    let (name, marked) = match text.strip_prefix(DESCENDING_MARK) {
        Some(name) => (name, true),
        None => (text, false),
    };
    if name.is_empty() {
        bail!(
            "`--sort` holds an empty column name. {}",
            column_advice::<T>()
        );
    }

    // A second mark is not part of a name. `--sort --reverse` gives clap the
    // text `--reverse` as the value of `--sort`, and no flag is a column.
    let column = (!name.starts_with(DESCENDING_MARK))
        .then(|| comparable_name(name))
        .and_then(|wanted| {
            T::COLUMNS
                .iter()
                .find(|column| comparable_name(column.name) == wanted)
        });
    let Some(column) = column else {
        // The mark is not part of a wrong name, but it is part of a flag.
        let shown = if name.starts_with(DESCENDING_MARK) {
            text
        } else {
            name
        };
        bail!(
            "`--sort` names a column that this list does not have: `{shown}`. {}",
            column_advice::<T>()
        );
    };

    Ok(PlannedKey {
        read: column.key,
        direction: if marked == reverse {
            Direction::Ascending
        } else {
            Direction::Descending
        },
    })
}

/// The sentence that gives each column of a listing.
fn column_advice<T: Sortable>() -> String {
    let names: Vec<&str> = T::COLUMNS.iter().map(|column| column.name).collect();
    format!(
        "Use one or more of these columns, with a comma between them: {}.",
        names.join(", ")
    )
}

/// The part of a column name that `ufa` compares: its letters and its digits,
/// in lower case.
///
/// So `load-avg-1m` names the column `Load Avg (1m)`, and a user does not have
/// to write a space, a parenthesis or a percent sign in a shell.
fn comparable_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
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
    let columns: Vec<&str> = T::COLUMNS.iter().map(|column| column.name).collect();
    let headers = T::Row::headers();

    (columns != headers).then(|| {
        format!(
            "the columns to sort by are {columns:?}, and the headers of the table are {headers:?}"
        )
    })
}

/// Which end of a column comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Ascending,
    Descending,
}

impl Direction {
    /// Turn an ascending order into an order in this direction.
    fn of(self, ascending: Ordering) -> Ordering {
        match self {
            Self::Ascending => ascending,
            Self::Descending => ascending.reverse(),
        }
    }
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
        if self.keys.is_empty() {
            return items;
        }

        // Each value is read once, not once for each comparison.
        let mut keyed: Vec<(Vec<SortKey>, T)> = items
            .into_iter()
            .map(|item| {
                let values = self.keys.iter().map(|key| (key.read)(&item)).collect();
                (values, item)
            })
            .collect();
        keyed.sort_by(|(a, _), (b, _)| self.compare(a, b));

        keyed.into_iter().map(|(_, item)| item).collect()
    }

    /// Compare two items by their values, one value for each key.
    ///
    /// # Returns
    ///
    /// The order in the first key that tells the two items apart.
    fn compare(&self, a: &[SortKey], b: &[SortKey]) -> Ordering {
        self.keys
            .iter()
            .zip(a.iter().zip(b))
            .map(|(key, (a, b))| a.compare(b, key.direction))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

/// The value of one item in one column.
///
/// Each constructor reads one type of value. A value that is absent or blank
/// is missing, and a missing value sorts last in both directions, so nobody
/// reads it as the smallest one. Text that is not of the type of its column
/// sorts between the values and the missing ones, also in both directions.
#[derive(Debug, Clone)]
pub struct SortKey(Read);

/// What a [`SortKey`] found in its column.
#[derive(Debug, Clone)]
enum Read {
    /// A value of the type of the column.
    Value(Value),
    /// Text that is not a value of the type of the column.
    Unreadable(String),
    /// Nothing.
    Missing,
}

/// A value, in the type that gives its order.
///
/// All values of one column are of one variant, because one constructor of
/// [`SortKey`] makes them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Text(String),
    Count(u64),
    Figure(Figure),
    Flag(bool),
    Address(IpAddr),
    Time(DateTime<Utc>),
    Version(Vec<VersionPart>),
}

/// A number that can have a fraction, with a total order.
#[derive(Debug, Clone, Copy)]
struct Figure(f64);

impl Ord for Figure {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for Figure {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Figure {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Figure {}

/// One part of a version: a run of digits, or the text between two runs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum VersionPart {
    /// The text between two numbers, in lower case.
    Text(String),
    /// A number, with no zeros at its start. A number with more digits is
    /// larger, and two numbers with the same count of digits have the order of
    /// their text. So no number is too long for its type.
    Number {
        /// How many digits the number has.
        length: usize,
        /// The digits.
        digits: String,
    },
}

impl VersionPart {
    /// Divide a version into its parts.
    ///
    /// # Arguments
    ///
    /// * `version` - The version, for example `4.0.6`.
    ///
    /// # Returns
    ///
    /// The parts, in the order of the text.
    fn all_of(version: &str) -> Vec<Self> {
        let mut parts = Vec::new();
        let mut rest = version;
        while let Some(first) = rest.chars().next() {
            let in_number = first.is_ascii_digit();
            let end = rest
                .find(|character: char| character.is_ascii_digit() != in_number)
                .unwrap_or(rest.len());
            let (run, after) = rest.split_at(end);
            parts.push(if in_number {
                let digits = run.trim_start_matches('0').to_string();
                Self::Number {
                    length: digits.len(),
                    digits,
                }
            } else {
                Self::Text(run.to_lowercase())
            });
            rest = after;
        }
        parts
    }
}

impl SortKey {
    /// Text, with no regard to case.
    pub fn text<'a>(text: impl Into<Option<&'a str>>) -> Self {
        Self::parsed(text.into(), |text| Some(Value::Text(text.to_lowercase())))
    }

    /// A whole number, such as a count, a number of seconds or a data rate.
    pub fn count(count: impl Into<Option<u64>>) -> Self {
        Self::value_or_missing(count.into().map(Value::Count))
    }

    /// A number that can have a fraction, such as a percentage.
    pub fn figure(figure: impl Into<Option<f64>>) -> Self {
        Self::value_or_missing(figure.into().map(|figure| Value::Figure(Figure(figure))))
    }

    /// A yes or a no. A no comes before a yes.
    pub fn flag(flag: bool) -> Self {
        Self(Read::Value(Value::Flag(flag)))
    }

    /// A network address. Each IPv4 address comes before each IPv6 address.
    pub fn address<'a>(address: impl Into<Option<&'a str>>) -> Self {
        Self::parsed(address.into(), |text| text.parse().ok().map(Value::Address))
    }

    /// An RFC 3339 time.
    pub fn time<'a>(time: impl Into<Option<&'a str>>) -> Self {
        Self::parsed(time.into(), |text| {
            DateTime::parse_from_rfc3339(text)
                .ok()
                .map(|time| Value::Time(time.with_timezone(&Utc)))
        })
    }

    /// A version, such as `4.0.6`. Each number in it sorts as a number, and
    /// text with no digit is not a version.
    pub fn version<'a>(version: impl Into<Option<&'a str>>) -> Self {
        Self::parsed(version.into(), |text| {
            text.contains(|character: char| character.is_ascii_digit())
                .then(|| Value::Version(VersionPart::all_of(text)))
        })
    }

    /// The key of a value that can be absent.
    fn value_or_missing(value: Option<Value>) -> Self {
        Self(value.map_or(Read::Missing, Read::Value))
    }

    /// The key of text that the controller sent.
    ///
    /// # Arguments
    ///
    /// * `text` - The text, if the controller sent any.
    /// * `parse` - Reads the text as a value of the type of the column.
    ///
    /// # Returns
    ///
    /// The key. Text that holds only blanks is missing.
    fn parsed(text: Option<&str>, parse: impl FnOnce(&str) -> Option<Value>) -> Self {
        let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
            return Self(Read::Missing);
        };
        Self(parse(text).map_or_else(|| Read::Unreadable(text.to_lowercase()), Read::Value))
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
    fn compare(&self, other: &Self, direction: Direction) -> Ordering {
        match (&self.0, &other.0) {
            (Read::Value(a), Read::Value(b)) => direction.of(a.cmp(b)),
            (Read::Unreadable(a), Read::Unreadable(b)) => direction.of(a.cmp(b)),
            // The direction does not touch this order, so a missing value is
            // last in both directions.
            (a, b) => a.group().cmp(&b.group()),
        }
    }
}

impl Read {
    /// The place of this kind of result among the others.
    fn group(&self) -> u8 {
        match self {
            Self::Value(_) => 0,
            Self::Unreadable(_) => 1,
            Self::Missing => 2,
        }
    }
}

/// Helpers for the tests of a listing that a user can sort.
#[cfg(test)]
pub(crate) mod testing {
    use super::{SortArgs, Sortable};

    /// The flags `--sort <sort>` and, when `reverse` is true, `--reverse`.
    pub(crate) fn flags(sort: &str, reverse: bool) -> SortArgs {
        SortArgs {
            sort: Some(sort.to_string()),
            reverse,
        }
    }

    /// What the test of a listing expects of one column.
    pub(crate) struct ColumnOrder {
        /// The header of the column, as the table shows it.
        pub(crate) header: &'static str,
        /// The labels of the items after `--sort <header>`.
        pub(crate) ascending: &'static str,
        /// The labels of the items after `--sort <header> --reverse`.
        pub(crate) descending: &'static str,
    }

    /// Assert that each column of `T` orders `items` by its value.
    ///
    /// The failure names each wrong column, not only the first one.
    ///
    /// # Arguments
    ///
    /// * `items` - Makes the items, in the order of the API.
    /// * `label` - Gives the one character that names an item.
    /// * `expected` - One entry for each column of the table, in the order of
    ///   the table. A column with no entry fails the test.
    pub(crate) fn assert_each_column_orders<T: Sortable>(
        items: impl Fn() -> Vec<T>,
        label: impl Fn(&T) -> char,
        expected: &[ColumnOrder],
    ) {
        let headers: Vec<&str> = expected.iter().map(|column| column.header).collect();
        let columns: Vec<&str> = T::COLUMNS.iter().map(|column| column.name).collect();
        assert_eq!(headers, columns, "each column needs an expected order");

        let mut failures = Vec::new();
        for column in expected {
            for (reverse, wanted) in [(false, column.ascending), (true, column.descending)] {
                let plan = flags(column.header, reverse)
                    .plan::<T>()
                    .unwrap_or_else(|error| panic!("a header must be a column: {error:#}"));
                let order: String = plan.apply(items()).iter().map(&label).collect();
                if order != wanted {
                    failures.push(format!(
                        "--sort {:?}, reverse {reverse}: expected {wanted}, got {order}",
                        column.header
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "wrong orders: {failures:#?}");
    }

    /// Short form of a [`ColumnOrder`].
    pub(crate) const fn column(
        header: &'static str,
        ascending: &'static str,
        descending: &'static str,
    ) -> ColumnOrder {
        ColumnOrder {
            header,
            ascending,
            descending,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::flags;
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
    /// has a place of its own, so an unexpected format moves no other row. Two
    /// such texts have the order of their text, in the direction of the column.
    #[test]
    fn a_value_that_does_not_parse_sorts_after_the_others_and_before_a_blank() {
        for (kind, blank, early, late, readable) in [
            (
                "time",
                SortKey::time(None),
                SortKey::time("today"),
                SortKey::time("Yesterday"),
                SortKey::time("2026-01-01T00:00:00Z"),
            ),
            (
                "address",
                SortKey::address(None),
                SortKey::address("0-not-an-address"),
                SortKey::address("1-not-an-address"),
                SortKey::address("10.0.0.1"),
            ),
            (
                "version",
                SortKey::version(None),
                SortKey::version("N/A"),
                SortKey::version("Unknown"),
                SortKey::version("4.0.6"),
            ),
        ] {
            let values = [
                ("blank", blank),
                ("late", late),
                ("early", early),
                ("readable", readable),
            ];

            let (up, down) = both_ways(&values);

            let ascending = ["readable", "early", "late", "blank"];
            let descending = ["readable", "late", "early", "blank"];
            assert_eq!(up, ascending, "{kind}, ascending");
            assert_eq!(down, descending, "{kind}, descending");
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

    /// An unstable sort keeps the order of a short list by accident, so this
    /// list is long.
    #[test]
    fn a_long_list_of_equal_items_keeps_the_order_of_the_api() {
        let plan = flags("device state", false)
            .plan::<Probe>()
            .expect("a probe has a state");
        let load = |index: u32| f64::from(index);
        let items: Vec<Probe> = (0..1000)
            .map(|index| Probe {
                name: "a probe",
                state: if index % 3 == 0 { "online" } else { "offline" },
                load: Some(load(index)),
            })
            .collect();

        let loads: Vec<Option<f64>> = plan.apply(items).iter().map(|probe| probe.load).collect();

        let offline = (0..1000).filter(|index| index % 3 != 0);
        let online = (0..1000).filter(|index| index % 3 == 0);
        let expected: Vec<Option<f64>> = offline.chain(online).map(|i| Some(load(i))).collect();
        assert_eq!(loads, expected);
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
