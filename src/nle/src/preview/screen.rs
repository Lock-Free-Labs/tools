//! The screen of the preview as rows of styled runs of text.
//!
//! The emulator gives a wide character such as `日` two cells, and it gives a
//! zero-width mark no cell. The UI draws a run with `single_cell` set in a box
//! of one cell width, and a run with `wide` set in a box of two cells, so the
//! columns stay aligned.

use std::collections::HashMap;

use termstate::cursor_settings::Effect;
use termvideo::cursor::Cursor;
use unicode_width::UnicodeWidthChar;

use super::cursor::Mark;
use super::playback::FRAMES_PER_SECOND;

/// The CSS property of the text color.
const CSS_COLOR: &str = "color";
/// The CSS property of the color behind the text.
const CSS_BACKGROUND_COLOR: &str = "background-color";
/// The CSS declaration of bold text.
const CSS_BOLD: &str = "font-weight:bold";
/// The CSS declaration of italic text.
const CSS_ITALIC: &str = "font-style:italic";
/// The CSS declaration of underlined text.
const CSS_UNDERLINE: &str = "text-decoration:underline";

/// The most rows between the cursor and a row that its effect goes over. A glow and a
/// shadow reach less than one row.
const EFFECT_ROWS: usize = 1;

/// A color as red, green, and blue.
pub type Rgb = (u8, u8, u8);

/// The look of one run of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// The color of the text.
    pub foreground: Rgb,
    /// The color behind the text.
    pub background: Rgb,
    /// Whether the text is bold.
    pub bold: bool,
    /// Whether the text is italic.
    pub italic: bool,
    /// Whether the text is underlined.
    pub underline: bool,
}

impl Style {
    /// The CSS declarations of this style.
    pub fn css(&self) -> String {
        let mut css = format!(
            "{CSS_COLOR}:{};{CSS_BACKGROUND_COLOR}:{}",
            hex(self.foreground),
            hex(self.background)
        );
        let flags = [
            (self.bold, CSS_BOLD),
            (self.italic, CSS_ITALIC),
            (self.underline, CSS_UNDERLINE),
        ];
        for declaration in flags
            .iter()
            .filter(|(is_set, _)| *is_set)
            .map(|(_, declaration)| declaration)
        {
            css.push(';');
            css.push_str(declaration);
        }
        css
    }
}

/// Cells of one row next to each other that have one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The characters of the run.
    pub text: String,
    /// The look of the run.
    pub style: Style,
    /// Whether the run is one character that the UI draws in a box of one cell.
    pub single_cell: bool,
    /// Whether the run is one wide character, which the UI draws in a box of
    /// two cells.
    pub wide: bool,
    /// The cursor, when it is on this run. The run is then one character.
    pub cursor: Option<Mark>,
}

impl Run {
    /// The CSS classes of the box of this run.
    pub fn classes(&self) -> String {
        let classes = [
            (self.single_cell, "cell"),
            (self.wide, "wide"),
            (self.cursor.is_some(), "cursor-cell"),
        ];
        let set: Vec<&str> = classes
            .into_iter()
            .filter_map(|(is_set, class)| is_set.then_some(class))
            .collect();
        set.join(" ")
    }
}

/// One row of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The runs of the row, from left to right.
    pub runs: Vec<Run>,
    /// Whether the effect of the cursor can go over this row. The UI then draws the
    /// text of the row above the effect.
    pub near_effect: bool,
}

/// The screen of a terminal, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// The number of columns.
    pub columns: usize,
    /// The rows, from top to bottom.
    pub rows: Vec<Row>,
    /// The color of a blank cell.
    pub background: Rgb,
}

impl Screen {
    /// The screen of `state`, `since_output` seconds after the last output event. The
    /// cursor is the one that a video shows at that time.
    pub fn of(state: &termstate::TerminalState, since_output: f64) -> Self {
        let cursor = Cursor::at(state, since_output, FRAMES_PER_SECOND);
        Self::of_with(&mut Colors::new(state), cursor.as_ref())
    }

    /// The screen of the state of `colors` with `cursor`. `colors` resolves the cell
    /// colors.
    fn of_with(colors: &mut Colors<'_>, cursor: Option<&Cursor>) -> Self {
        let state = colors.state;
        let rows = state
            .get_grid()
            .iter()
            .enumerate()
            .map(|(row_index, cells)| Row {
                runs: runs_of(
                    colors,
                    cells,
                    cursor.filter(|cursor| cursor.row == row_index),
                ),
                near_effect: cursor.is_some_and(|cursor| {
                    cursor.look.settings.effect != Effect::None
                        && cursor.row.abs_diff(row_index) <= EFFECT_ROWS
                }),
            })
            .collect();
        let theme = state.get_theme();
        let blank = termstate::Cell {
            ch: ' ',
            fg_color: theme.foreground,
            bg_color: theme.background,
            ..termstate::Cell::default()
        };
        Self {
            columns: state.width,
            rows,
            background: colors.of(&blank).1,
        }
    }

    /// The text of each row: the texts of its runs, joined.
    pub fn row_texts(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| row.runs.iter().map(|run| run.text.as_str()).collect())
            .collect()
    }
}

/// The two colors of a cell: the foreground and the background.
type ColorPair = (Rgb, Rgb);

/// The colors that one terminal draws its cells with. `resolve_cell_colors`
/// walks the 256 entries of the palette at each call, but its answer depends
/// only on the two colors of the cell, and a screen holds few pairs. Thus
/// each pair resolves one time.
struct Colors<'a> {
    state: &'a termstate::TerminalState,
    /// The last pair and its answer. Cells next to each other mostly share them.
    last: Option<(ColorPair, ColorPair)>,
    /// Each pair that resolved, and its answer.
    resolved: HashMap<ColorPair, ColorPair>,
    /// The count of calls of `resolve_cell_colors`.
    #[cfg(test)]
    resolutions: usize,
}

impl<'a> Colors<'a> {
    /// The colors of the cells of `state`.
    fn new(state: &'a termstate::TerminalState) -> Self {
        Self {
            state,
            last: None,
            resolved: HashMap::new(),
            #[cfg(test)]
            resolutions: 0,
        }
    }

    /// The foreground and the background that `cell` draws with.
    fn of(&mut self, cell: &termstate::Cell) -> ColorPair {
        let pair = (cell.fg_color, cell.bg_color);
        if let Some((last_pair, answer)) = self.last {
            if last_pair == pair {
                return answer;
            }
        }
        let answer = match self.resolved.get(&pair) {
            Some(&answer) => answer,
            None => {
                #[cfg(test)]
                {
                    self.resolutions += 1;
                }
                let answer = self.state.resolve_cell_colors(cell);
                self.resolved.insert(pair, answer);
                answer
            }
        };
        self.last = Some((pair, answer));
        answer
    }

    /// The count of calls of `resolve_cell_colors` so far.
    #[cfg(test)]
    fn resolutions(&self) -> usize {
        self.resolutions
    }
}

/// The style of one cell.
fn style_of(colors: &mut Colors<'_>, cell: &termstate::Cell) -> Style {
    let (foreground, background) = colors.of(cell);
    Style {
        foreground,
        background,
        bold: cell.bold,
        italic: cell.italic,
        underline: cell.underline,
    }
}

/// The runs of one row of cells. Cells next to each other with one style merge.
/// The character at the column of `cursor` is a run of its own.
fn runs_of(
    colors: &mut Colors<'_>,
    cells: &[termstate::Cell],
    cursor: Option<&Cursor>,
) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut column = 0;
    while let Some(cell) = cells.get(column) {
        let wide = cells
            .get(column + 1)
            .is_some_and(termstate::Cell::is_wide_continuation)
            && !cell.is_wide_continuation();
        let covered = if wide {
            column..column + 2
        } else {
            column..column + 1
        };
        let style = style_of(colors, cell);
        let ch = if cell.ch.is_control() { ' ' } else { cell.ch };
        let cursor = cursor
            .filter(|cursor| covered.contains(&cursor.column))
            .map(|cursor| Mark::new(cursor, style, ch, cursor.column - column));
        let single_cell = wide || ch.width() != Some(1);
        match runs.last_mut() {
            Some(run)
                if run.style == style
                    && !run.single_cell
                    && !single_cell
                    && run.cursor.is_none()
                    && cursor.is_none() =>
            {
                run.text.push(ch);
            }
            _ => runs.push(Run {
                text: ch.to_string(),
                style,
                single_cell,
                wide,
                cursor,
            }),
        }
        column = covered.end;
    }
    runs
}

/// The CSS hex form of a color: `#rrggbb`, lowercase.
pub fn hex((red, green, blue): Rgb) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

#[cfg(test)]
mod tests;
