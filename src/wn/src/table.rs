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
//! A plan that says what a stream waits for is one graph, and the first open
//! step of a stream can then wait for work of another stream. Its row names
//! that work and no command, because a command sends somebody to work that
//! cannot start.
//!
//! # The width
//!
//! The columns give way in a fixed order.
//!
//! The titles give way first. They are cut to the columns that are left, down
//! to [`KEPT_TITLE_WIDTH`] columns, or to the widest title when that is less.
//!
//! The lists of blockers give way next. A list that does not fit keeps its
//! first numbers and counts the rest, as in `#100, #101 +4`. The cut is always
//! between two numbers, because a part of a number names a different issue. A
//! list keeps its first number and the count.
//!
//! Then the titles give way again. A window that leaves less than the word
//! `Title` needs drops the column of the titles, and the lists get the columns
//! back that they gave to the titles.
//!
//! The labels give way last, because a label is written by hand and has no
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
//!
//! A stream can wait for work that no stream of the plan holds. That work gets
//! no row, because a row is a stream. The notes about it stand under the name
//! of each stream that waits for it, so a number the repository does not have
//! never turns the run red with no word about the cause.

use std::collections::BTreeSet;

use colored::{ColoredString, Colorize};
use textfit::truncate_to_budget;
use unicode_width::UnicodeWidthStr;

use crate::chain::IssueNumber;
use crate::graph::Graph;
use crate::plan::Step;
use crate::render::{
    notes, nothing_to_start, numbers_text, ready_steps, Action, InFlight, COLUMN_GAP, GRAPH_EMPTY,
    MIN_LABEL_WIDTH,
};
use crate::report::{Entry, Report, States};
use crate::shown::Shown;
use crate::StartCommand;

/// The header over the labels of the streams.
const STREAM_HEADER: &str = "Stream";

/// The header over the step of each stream.
const NEXT_HEADER: &str = "Next";

/// The header over the title of each step.
const TITLE_HEADER: &str = "Title";

/// The header over the work that holds a step back.
const WAITS_HEADER: &str = "Waits for";

/// The header over the command that starts each step.
const START_HEADER: &str = "Start";

/// The title cell of a stream where every step is finished.
const EVERY_ISSUE_CLOSED: &str = "every issue closed";

/// The columns the titles keep while a list of blockers can still give way.
///
/// The reason of a closed stream stays readable at this width. The text is
/// ASCII, so its length is its width.
const KEPT_TITLE_WIDTH: usize = EVERY_ISSUE_CLOSED.len();

/// The title cell of a stream where nothing is open and the stream is not
/// finished.
const NO_ISSUE_OPEN: &str = "no issue open";

/// The characters that part the letter of a stream from the name of it, as in
/// `A — visualizers` and `A: visualizers`.
const ID_SEPARATORS: [char; 6] = ['—', '–', '-', ':', '.', ')'];

/// One stream of a plan, as the plan writes it.
#[derive(Debug, Clone, Copy)]
pub struct Stream<'a> {
    /// The label the plan gave the stream. `None` for a chain, which is one
    /// stream with no name.
    pub label: Option<&'a Shown>,
    /// The steps of the stream, in the order the plan writes them.
    pub steps: &'a [Step],
}

/// One stream of a plan, as the table answers it.
pub struct Line {
    /// The label of the [`Stream`]. Empty for a chain.
    label: String,
    /// What the answer says about each step of the stream.
    report: Report,
    /// The same, with the work that the stream waits for and that no stream
    /// holds. The notes of the stream come out of it.
    noted: Report,
}

impl Line {
    /// The lines of `streams` that stand apart, so nothing outside a stream
    /// holds a step of it back.
    #[must_use]
    pub fn apart(streams: &[Stream], states: &States) -> Vec<Self> {
        streams
            .iter()
            .map(|stream| {
                let report = Report::of_steps(stream.steps, states);
                Self {
                    label: stream.label.map(Shown::to_string).unwrap_or_default(),
                    noted: report.clone(),
                    report,
                }
            })
            .collect()
    }

    /// The lines of `streams` that are one `graph`, whose answer is `report`.
    #[must_use]
    pub fn joined(streams: &[Stream], graph: &Graph, report: &Report) -> Vec<Self> {
        let position_of = |step: &Step| {
            graph
                .steps()
                .iter()
                .position(|held| held.number() == step.number())
        };
        let of_a_stream: BTreeSet<usize> = streams
            .iter()
            .flat_map(|stream| stream.steps)
            .filter_map(position_of)
            .collect();
        streams
            .iter()
            .map(|stream| {
                let own: Vec<usize> = stream.steps.iter().filter_map(position_of).collect();
                // The walk goes back from the steps of the stream, and it stops
                // at a step of a stream, because that stream has its own line.
                let mut reached = own.clone();
                let mut walked = 0;
                while let Some(&position) = reached.get(walked) {
                    walked += 1;
                    for earlier in graph.before(position) {
                        if !of_a_stream.contains(earlier) && !reached.contains(earlier) {
                            reached.push(*earlier);
                        }
                    }
                }
                Self {
                    label: stream.label.map(Shown::to_string).unwrap_or_default(),
                    report: report.part(&own),
                    noted: report.part(&reached),
                }
            })
            .collect()
    }

    /// Does the repository have every number of the stream, and every number
    /// it waits for that no stream holds?
    #[must_use]
    pub fn every_number_is_known(&self) -> bool {
        self.noted.missing().is_empty()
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
    /// The first open step of the stream.
    next: String,
    /// The title of that step.
    title: String,
    /// The work that step waits for. Empty for a step somebody can take now.
    waits: Vec<IssueNumber>,
    /// What to do with that step. Empty for a step that waits.
    start: String,
}

impl Row {
    /// The row of `line`, in a plan whose open pull requests `in_flight`
    /// holds.
    fn of(line: &Line, in_flight: &InFlight, start: &StartCommand) -> Self {
        let stream = line.label.clone();
        let first_open = line
            .report
            .entries()
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.status.is_open());
        let Some((position, entry)) = first_open else {
            return Self {
                stream,
                title: why_nothing_is_open(&line.report).to_string(),
                ..Self::default()
            };
        };
        let action = Action::of(entry, in_flight);
        let step = Self {
            stream,
            ..Self::of_ready(entry, &action, start)
        };
        if line.report.is_ready(position) {
            return step;
        }
        Self {
            waits: line.report.waits_for(position).to_vec(),
            start: String::new(),
            ..step
        }
    }

    /// The row of the step `entry`, which somebody can take now, with no
    /// stream.
    fn of_ready(entry: &Entry, action: &Action, start: &StartCommand) -> Self {
        Self {
            next: action.name(),
            title: entry.title.clone(),
            start: action.instruction(start),
            ..Self::default()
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
    fn new(header: &str, rows: &[Row], cell: impl Fn(&Row) -> String) -> Self {
        Self {
            header: header.to_string(),
            cells: rows.iter().map(cell).collect(),
            paint: |text| text.normal(),
        }
    }

    /// This column, with `paint` as the paint of its cells.
    fn painted(self, paint: fn(&str) -> ColoredString) -> Self {
        Self { paint, ..self }
    }

    /// This column, or `None` when no row writes anything in it.
    fn if_written(self) -> Option<Self> {
        let written = self.cells.iter().any(|cell| !cell.is_empty());
        written.then_some(self)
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
fn room_beside<'a>(columns: impl IntoIterator<Item = &'a Column>, width: usize) -> usize {
    let taken: usize = columns
        .into_iter()
        .map(|column| column.width() + COLUMN_GAP)
        .sum();
    width.saturating_sub(taken)
}

/// The list of `numbers` in `budget` columns.
///
/// A list that does not fit keeps as many of its first numbers as fit, and
/// counts the rest, as in `#100, #101 +4`. The first number always stays, also
/// when it does not fit. A list of one number is always written whole.
fn numbers_within(numbers: &[IssueNumber], budget: usize) -> String {
    let mut text = numbers_text(numbers);
    for kept in (1..numbers.len()).rev() {
        if UnicodeWidthStr::width(text.as_str()) <= budget {
            break;
        }
        let (named, rest) = numbers.split_at(kept);
        text = format!("{} +{}", numbers_text(named), rest.len());
    }
    text
}

/// The table of `rows`, one line of text for the header and one for each row.
///
/// Two columns stand only when a row writes something in them. A chain has no
/// label, and most plans hold no stream that waits.
fn paint(rows: &[Row], width: usize) -> Vec<String> {
    let stream = Column::new(STREAM_HEADER, rows, |row| row.stream.clone()).if_written();
    let next = Column::new(NEXT_HEADER, rows, |row| row.next.clone()).painted(|text| text.bold());
    let title = Column::new(TITLE_HEADER, rows, |row| row.title.clone());
    let start =
        Column::new(START_HEADER, rows, |row| row.start.clone()).painted(|text| text.cyan().bold());

    // The room of the lists and the titles beside the whole labels.
    let room = room_beside(stream.iter().chain([&next, &start]), width);
    let kept_title = title.width().min(KEPT_TITLE_WIDTH);
    let list_budget = room
        .saturating_sub(kept_title.saturating_add(COLUMN_GAP))
        .max(UnicodeWidthStr::width(WAITS_HEADER));
    let waits_in = |budget: usize| {
        Column::new(WAITS_HEADER, rows, |row| numbers_within(&row.waits, budget)).if_written()
    };
    let mut waits = waits_in(list_budget);
    let beside_the_titles = stream.iter().chain([&next]).chain(&waits).chain([&start]);
    if room_beside(beside_the_titles, width) < UnicodeWidthStr::width(TITLE_HEADER) {
        // No title stands, so the lists take back what they gave to the titles.
        waits = waits_in(room.max(UnicodeWidthStr::width(WAITS_HEADER)));
    }

    let after_the_title: Vec<Column> = waits.into_iter().chain([start]).collect();
    let label_room = room_beside([&next].into_iter().chain(&after_the_title), width);
    let mut columns: Vec<Column> = stream
        .map(|stream| stream.cut(label_room.max(MIN_LABEL_WIDTH)))
        .into_iter()
        .chain([next])
        .collect();
    let title_room = room_beside(columns.iter().chain(&after_the_title), width);
    if title_room >= UnicodeWidthStr::width(TITLE_HEADER) {
        columns.push(title.cut(title_room));
    }
    columns.extend(after_the_title);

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
/// A plan with no step in any stream holds no work, and the answer is the
/// sentence that says so. A header over nothing answers nothing.
///
/// `repo`, `width`, and `start` mean what they mean in
/// [`crate::render::render`].
#[must_use]
pub fn render_table(lines: &[Line], repo: &str, width: usize, start: &StartCommand) -> String {
    if lines.iter().all(|line| line.report.entries().is_empty()) {
        return GRAPH_EMPTY.dimmed().to_string();
    }
    let in_flight = InFlight::of(lines.iter().flat_map(|line| line.noted.entries()));
    let rows: Vec<Row> = lines
        .iter()
        .map(|line| Row::of(line, &in_flight, start))
        .collect();

    let labels: Vec<&str> = lines.iter().map(|line| line.label.as_str()).collect();
    let said: Vec<String> = lines
        .iter()
        .flat_map(|line| {
            let name = name_in_a_note(&line.label, &labels);
            notes(&line.noted, repo).into_iter().map(move |note| {
                if name.is_empty() {
                    note
                } else {
                    format!("{name}: {note}")
                }
            })
        })
        .collect();
    page(paint(&rows, width), said)
}

/// Paint a plan drawn as a picture as one table, with one row for each step
/// somebody can take now, and the notes that the picture earns under it.
///
/// A picture has no streams, so no column names one, and no name stands in
/// front of a note. A picture with no ready step gets the sentence that says
/// why in the place of the table. `repo`, `width`, and `start` mean what they
/// mean in [`crate::render::render`].
#[must_use]
pub fn render_ready_steps(
    report: &Report,
    repo: &str,
    width: usize,
    start: &StartCommand,
) -> String {
    let rows: Vec<Row> = ready_steps(report)
        .iter()
        .map(|(entry, action)| Row::of_ready(entry, action, start))
        .collect();
    let table = if rows.is_empty() {
        vec![nothing_to_start(report)]
    } else {
        paint(&rows, width)
    };
    page(table, notes(report, repo))
}

/// The lines of a table and the notes under them, as one text.
fn page(mut table: Vec<String>, notes: Vec<String>) -> String {
    if !notes.is_empty() {
        table.push(String::new());
        table.extend(notes);
    }
    table.join("\n")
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
/// A word such as `daemon` or `The` is no id, and neither is the article of
/// `A second pass`. A note that wrote it would name no stream. Thus a letter
/// with no digit is an id only before one of [`ID_SEPARATORS`], or as the whole
/// label.
fn id_of(label: &str) -> Option<&str> {
    let word = label.split_whitespace().next()?;
    let id = word.trim_end_matches(|c: char| !c.is_alphanumeric());
    let digits = id.strip_prefix(|c: char| c.is_ascii_uppercase())?;
    let rest = label.trim_start().strip_prefix(id)?.trim_start();
    let parted = !digits.is_empty() || rest.is_empty() || rest.starts_with(ID_SEPARATORS);
    (parted && digits.chars().all(|c| c.is_ascii_digit())).then_some(id)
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

    /// The step a plan writes as `#number`.
    fn step(number: u64) -> Step {
        let number = IssueNumber::new(number).expect("the test number is an issue number");
        Step::new(number, None)
    }

    /// One stream with an issue to start, and one with nothing to start.
    fn two_streams() -> Vec<Line> {
        let states = States::of(vec![
            entry(350, Status::Open, "The terminal"),
            entry(187, Status::Done, "The size"),
            entry(314, Status::Done, "The case"),
        ]);
        Line::apart(
            &[
                Stream {
                    label: Some(&Shown::one_line("S1 ic")),
                    steps: &[step(350), step(187)],
                },
                Stream {
                    label: Some(&Shown::one_line("S2 crap")),
                    steps: &[step(314)],
                },
            ],
            &states,
        )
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
