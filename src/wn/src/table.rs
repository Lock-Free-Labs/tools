//! Painting the answer as one table: one row for each stream of a plan.
//!
//! [`crate::render`] writes a block for each stream, which is the shape for a
//! reader who walks one stream. A reader who picks a stream reads the titles
//! side by side, and a reader who pastes the answer wants seven lines and not
//! forty. The table is the same answer in one screen.
//!
//! # A row holds one step
//!
//! The step is the first open step of the stream. No row carries a mark,
//! because the mark of a block parts the step to take from the steps around
//! it, and a table has no steps around it.
//!
//! # The width
//!
//! The titles give way first. Each other column is as wide as its widest cell,
//! and the titles are cut to the columns that are left. A window that leaves
//! none drops the column of the titles.
//!
//! The labels give way next, because a label is written by hand and has no
//! bound on its length. They keep [`MIN_LABEL_WIDTH`] columns, as they do in
//! the summary of the blocks. In a window too narrow for that, a line runs past
//! the edge, because a row that names no stream answers nothing.
//!
//! # The color
//!
//! The header is dimmed, and so is a row that names nothing to start. In each
//! other row, the step is bold and the command is cyan, as the answer line of a
//! chain paints them.
//!
//! # The notes stand under the table
//!
//! A note keeps the text that a block gives it, and the name of its stream
//! stands in front of it.

use colored::{ColoredString, Colorize};
use textfit::truncate_to_budget;
use unicode_width::UnicodeWidthStr;

use crate::render::{notes, Action, InFlight, COLUMN_GAP, MIN_LABEL_WIDTH};
use crate::report::Report;
use crate::StartCommand;

/// The header over the labels of the streams.
const STREAM_HEADER: &str = "Stream";

/// The header over the step of each stream.
const NEXT_HEADER: &str = "Next";

/// The header over the title of each step.
const TITLE_HEADER: &str = "Title";

/// The header over the command that starts each step.
const START_HEADER: &str = "Start";

/// The title cell of a stream where every step is finished.
const EVERY_ISSUE_CLOSED: &str = "every issue closed";

/// The title cell of a stream where nothing is open and the stream is not
/// finished.
const NO_ISSUE_OPEN: &str = "no issue open";

/// One stream of a plan, as the table answers it.
pub struct Line {
    /// The label the plan gave the stream. Empty for a chain, which is one
    /// stream with no name.
    label: String,
    /// What GitHub says about every step of the stream.
    report: Report,
}

impl Line {
    /// The stream `label`, which stands apart from every other stream.
    #[must_use]
    pub fn apart(label: &str, report: Report) -> Self {
        Self {
            label: label.to_string(),
            report,
        }
    }

    /// Does the repository have every number of the stream?
    #[must_use]
    pub fn every_number_is_known(&self) -> bool {
        self.report.missing().is_empty()
    }
}

/// The text of each cell of one row.
///
/// The color is no part of it, because the width of a column comes out of the
/// text alone.
#[derive(Default)]
struct Row {
    /// The label of the stream.
    stream: String,
    /// The step to take.
    next: String,
    /// The title of that step.
    title: String,
    /// What to do with that step.
    start: String,
}

impl Row {
    /// The row of `line`, in a plan whose open pull requests `in_flight`
    /// holds.
    fn of(line: &Line, in_flight: &InFlight, start: &StartCommand) -> Self {
        let stream = line.label.clone();
        let Some(entry) = line.report.next_entry() else {
            return Self {
                stream,
                title: why_nothing_is_open(&line.report).to_string(),
                ..Self::default()
            };
        };
        let action = Action::of(entry, in_flight);
        Self {
            stream,
            next: action.name(),
            title: entry.title.clone(),
            start: action.instruction(start),
        }
    }

    /// The shade of the row: dimmed when it names nothing to start.
    fn shade(&self) -> Shade {
        if self.start.is_empty() {
            Shade::Dimmed
        } else {
            Shade::Bright
        }
    }
}

/// How a [`Row`] is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shade {
    /// Each cell in the paint of its column.
    Bright,
    /// The whole line dimmed, for a line that names nothing to start.
    Dimmed,
}

/// What the title cell says for a stream that has no open step.
///
/// A stream that names a number nobody could read is not finished, and neither
/// is a stream with no step at all. To call either of them closed is a guess.
fn why_nothing_is_open(report: &Report) -> &'static str {
    let entries = report.entries();
    if !entries.is_empty() && entries.iter().all(|entry| entry.status.is_finished()) {
        EVERY_ISSUE_CLOSED
    } else {
        NO_ISSUE_OPEN
    }
}

/// One column of the table: a header, and one cell for each row under it.
struct Column {
    header: String,
    cells: Vec<String>,
    /// The paint of a cell in a [`Shade::Bright`] row.
    paint: fn(&str) -> ColoredString,
}

impl Column {
    /// The column that writes `cell` of each row under `header`, in the color
    /// of the terminal.
    fn new(header: &str, rows: &[Row], cell: fn(&Row) -> &str) -> Self {
        Self {
            header: header.to_string(),
            cells: rows.iter().map(|row| cell(row).to_string()).collect(),
            paint: |text| text.normal(),
        }
    }

    /// This column, with `paint` as the paint of its cells.
    fn painted(self, paint: fn(&str) -> ColoredString) -> Self {
        Self { paint, ..self }
    }

    /// Does no row write anything in this column?
    fn is_empty(&self) -> bool {
        self.cells.iter().all(String::is_empty)
    }

    /// The columns of the terminal that the widest cell occupies, the header
    /// included.
    fn width(&self) -> usize {
        self.cells
            .iter()
            .chain([&self.header])
            .map(|cell| UnicodeWidthStr::width(cell.as_str()))
            .max()
            .unwrap_or(0)
    }

    /// This column, with each cell and the header cut to `budget`.
    fn cut(self, budget: usize) -> Self {
        Self {
            header: truncate_to_budget(&self.header, budget),
            cells: self
                .cells
                .iter()
                .map(|cell| truncate_to_budget(cell, budget))
                .collect(),
            ..self
        }
    }
}

/// The columns of the terminal that `width` leaves for one more column beside
/// `columns`, with a gap between each of them.
fn room_beside(columns: &[&Column], width: usize) -> usize {
    let taken: usize = columns
        .iter()
        .map(|column| column.width() + COLUMN_GAP)
        .sum();
    width.saturating_sub(taken)
}

/// The table of `rows`, one line of text for the header and one for each row.
fn paint(rows: &[Row], width: usize) -> Vec<String> {
    let stream = Column::new(STREAM_HEADER, rows, |row| &row.stream);
    let next = Column::new(NEXT_HEADER, rows, |row| &row.next).painted(|text| text.bold());
    let start =
        Column::new(START_HEADER, rows, |row| &row.start).painted(|text| text.cyan().bold());
    let title = Column::new(TITLE_HEADER, rows, |row| &row.title);

    let label_room = room_beside(&[&next, &start], width);
    let stream = stream.cut(label_room.max(MIN_LABEL_WIDTH));

    // A chain has no label, so its row starts at the step.
    let mut columns = if stream.is_empty() {
        vec![next]
    } else {
        vec![stream, next]
    };
    let beside: Vec<&Column> = columns.iter().chain([&start]).collect();
    let title_room = room_beside(&beside, width);
    if title_room > 0 {
        columns.push(title.cut(title_room));
    }
    columns.push(start);

    let mut lines = vec![line_of(&columns, Shade::Dimmed, |column| &column.header)];
    lines.extend(rows.iter().enumerate().map(|(place, row)| {
        line_of(&columns, row.shade(), |column| {
            column.cells.get(place).map_or("", String::as_str)
        })
    }));
    lines
}

/// One line of the table: the text `cell` gives for each of `columns`, with
/// each text at the place of its column.
///
/// The line ends at its last text. A cell with no text after it gets no pad,
/// so no line ends in spaces.
fn line_of<'a>(
    columns: &'a [Column],
    shade: Shade,
    cell: impl Fn(&'a Column) -> &'a str,
) -> String {
    let mut line = String::new();
    // The spaces before the next text. They are written with that text, so a
    // line with no more text writes none.
    let mut pad = 0;
    for column in columns {
        let text = cell(column);
        if !text.is_empty() {
            line.push_str(&" ".repeat(pad));
            match shade {
                Shade::Bright => line.push_str(&(column.paint)(text).to_string()),
                Shade::Dimmed => line.push_str(text),
            }
            pad = 0;
        }
        pad += column
            .width()
            .saturating_sub(UnicodeWidthStr::width(text))
            .saturating_add(COLUMN_GAP);
    }
    match shade {
        Shade::Bright => line,
        Shade::Dimmed => line.dimmed().to_string(),
    }
}

/// Paint a plan as one table, with one row for each of `lines`, and the notes
/// that the streams earn under it.
///
/// `repo`, `width`, and `start` mean what they mean in
/// [`crate::render::render`].
#[must_use]
pub fn render_table(lines: &[Line], repo: &str, width: usize, start: &StartCommand) -> String {
    let in_flight = InFlight::of(lines.iter().flat_map(|line| line.report.entries()));
    let rows: Vec<Row> = lines
        .iter()
        .map(|line| Row::of(line, &in_flight, start))
        .collect();
    let mut text = paint(&rows, width);

    let labels: Vec<&str> = lines.iter().map(|line| line.label.as_str()).collect();
    let said: Vec<String> = lines
        .iter()
        .flat_map(|line| {
            let name = name_in_a_note(&line.label, &labels);
            notes(&line.report, repo).into_iter().map(move |note| {
                if name.is_empty() {
                    note
                } else {
                    format!("{name}: {note}")
                }
            })
        })
        .collect();
    if !said.is_empty() {
        text.push(String::new());
        text.extend(said);
    }
    text.join("\n")
}

/// The name that a note writes for the stream `label` of a plan whose streams
/// are `labels`.
///
/// It is the id that opens the label, when that id names one stream alone. A
/// label is written by hand and has no bound on its length, and the row of the
/// stream starts with the same id. A label that opens with no id, and an id
/// that two streams share, give the whole label, because a note must name one
/// stream.
fn name_in_a_note<'a>(label: &'a str, labels: &[&str]) -> &'a str {
    let id = id_of(label);
    let holders = labels.iter().filter(|other| id_of(other) == id).count();
    match id {
        Some(id) if holders == 1 => id,
        _ => label,
    }
}

/// The id that opens `label`, such as the `S1` of `S1 — lifecycle` and the `A`
/// of `A — visualizers`: one capital letter, and then digits or nothing.
///
/// A word such as `daemon` or `The` is no id. A note that wrote it would name
/// no stream.
fn id_of(label: &str) -> Option<&str> {
    let word = label.split_whitespace().next()?;
    let id = word.trim_end_matches(|c: char| !c.is_alphanumeric());
    let mut letters = id.chars();
    let opens = letters.next().is_some_and(|c| c.is_ascii_uppercase());
    (opens && letters.all(|c| c.is_ascii_digit())).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::chain::IssueNumber;
    use crate::report::{Entry, Kind, Status};

    /// The repository the test states come from.
    const REPO: &str = "timmattison/tools";

    /// The issue `number`, as GitHub answers it.
    fn entry(number: u64, status: Status, title: &str) -> Entry {
        Entry {
            number: IssueNumber::new(number).expect("the test number is an issue number"),
            title: title.to_string(),
            status,
            kind: Some(Kind::Issue),
            closes: None,
            blocked_by: Vec::new(),
        }
    }

    /// One stream with an issue to start, and one with nothing to start.
    fn two_streams() -> Vec<Line> {
        vec![
            Line::apart(
                "S1 ic",
                Report::build(vec![
                    entry(350, Status::Open, "The terminal"),
                    entry(187, Status::Done, "The size"),
                ]),
            ),
            Line::apart(
                "S2 crap",
                Report::build(vec![entry(314, Status::Done, "The case")]),
            ),
        ]
    }

    /// The table of [`two_streams`], with its color.
    fn painted() -> String {
        testcolor::with_forced_ansi(|| {
            render_table(&two_streams(), REPO, 80, &StartCommand::new(None))
        })
    }

    #[test]
    fn the_header_and_a_row_with_nothing_to_start_are_dimmed_whole() {
        // One paint covers the whole line, its spaces included. The quiet half
        // of the table is then one shade, and the rows to act on stand out.
        let table = painted();
        let lines: Vec<&str> = table.lines().collect();
        let (header, closed) = testcolor::with_forced_ansi(|| {
            (
                "Stream   Next  Title               Start"
                    .dimmed()
                    .to_string(),
                "S2 crap        every issue closed".dimmed().to_string(),
            )
        });
        assert_eq!(lines[0], header);
        assert_eq!(lines[2], closed);
    }

    #[test]
    fn the_number_is_bold_and_the_command_is_cyan_and_bold() {
        let table = painted();
        let row = table.lines().nth(1).expect("the table holds a row");
        let expected = testcolor::with_forced_ansi(|| {
            format!(
                "S1 ic    {}  The terminal        {}",
                "#350".bold(),
                "si 350".cyan().bold()
            )
        });
        assert_eq!(row, expected);
    }

    #[test]
    fn the_table_carries_color_and_strips_back_to_the_glyphs() {
        assert_eq!(
            testcolor::strip_ansi(&painted()),
            "\
Stream   Next  Title               Start
S1 ic    #350  The terminal        si 350
S2 crap        every issue closed

S1: #187 is already closed, out of order."
        );
    }
}
