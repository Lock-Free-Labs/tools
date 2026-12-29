//! The screen of a recording that shows a text annotation or a zoom. In this
//! module, an annotation is a text annotation, because the player does not draw a
//! highlight.
//!
//! The player does not write the recorded bytes of such a recording. It feeds
//! them to the emulator of `termstate`, dims the cells outside the region of a
//! zoom, puts the annotations over the cells, and writes the cells that changed.
//! Thus it knows the usual colors of a dim cell and the cells under an annotation,
//! and it puts them back when the zoom or the annotation ends.
//!
//! A terminal cannot draw its cells larger, thus a zoom has no scale here.
//! `specs/2026-12-24-nle-zoom-design.md` holds the rules of a zoom.

use anyhow::Result;
use termstate::paint::{glyph_of, Glyph, Look, Writer};
use termstate::{Cell, ColorSource, TerminalState, TerminalTheme, WIDE_CONTINUATION};
use termvideo::annotation::{
    columns_of, in_draw_order, opacity, parse_color, to_channel, wrapped_lines, AnnotationPosition,
    TextAnnotation,
};
use termvideo::zoom::{View, ZoomTrack};
use unicode_width::UnicodeWidthChar;

use crate::Recording;

/// The sequences that give an empty screen with the default colors and a hidden
/// cursor.
const EMPTY_SCREEN: &str = "\x1b[0m\x1b[2J\x1b[?25l";

/// A 24-bit color: red, green, and blue.
type Color = (u8, u8, u8);

/// The color that the dim of a zoom goes to. A fade starts from it when the
/// recording sets no background.
const BLACK: Color = (0, 0, 0);

/// The most cells of a recording that has annotations or zooms. A damaged size in
/// the file then does not take all the memory. The keystroke HUD of `nle` has the
/// same limit.
const MAX_CELLS: usize = 1_000_000;

/// The columns and the rows of a terminal.
#[derive(Debug, Clone, Copy)]
struct Size {
    columns: usize,
    rows: usize,
}

impl From<(u16, u16)> for Size {
    fn from((columns, rows): (u16, u16)) -> Self {
        Self {
            columns: columns.into(),
            rows: rows.into(),
        }
    }
}

/// The screen of a recording that has annotations or zooms, on the terminal of
/// the viewer.
pub struct AnnotatedScreen {
    /// The terminal of the recording, at the time of the last output that it
    /// got.
    emulator: TerminalState,
    recording: Size,
    viewer: Size,
    /// The annotations that show, in the order of their draw.
    notes: Vec<TextAnnotation>,
    /// The zooms, for the size of the recording.
    zooms: ZoomTrack,
    /// The time when the last annotation or the last zoom ends.
    end: f64,
    layout: Layout,
    /// The model of the terminal of the viewer, or `None` before the first
    /// paint and after a resize.
    writer: Option<Writer>,
    /// The time of the last paint.
    painted: Option<f64>,
}

impl AnnotatedScreen {
    /// The screen of `recording` on a terminal of `viewer` columns and rows, or
    /// `None` when the recording has no annotation and no zoom that shows.
    ///
    /// # Errors
    ///
    /// Returns an error when the recording has more than [`MAX_CELLS`] cells.
    pub fn new(recording: &Recording, viewer: (u16, u16)) -> Result<Option<Self>> {
        let notes = in_draw_order(&recording.annotations);
        let (width, height) = (recording.width, recording.height);
        let zooms = ZoomTrack::new(&recording.zooms, width, height);
        let ends = notes.iter().map(|note| note.start + note.duration);
        let Some(end) = ends.chain(zooms.end()).reduce(f64::max) else {
            return Ok(None);
        };
        anyhow::ensure!(
            usize::from(width) * usize::from(height) <= MAX_CELLS,
            "The recording is {width}x{height} cells, and beta play draws a recording that has \
             text annotations or zooms only up to {MAX_CELLS} cells. Correct `width` and `height` \
             in the file, or remove `annotations` and `zooms` from the file to play it without \
             them."
        );
        let size = Size::from((width, height));
        let viewer = Size::from(viewer);
        Ok(Some(Self {
            emulator: emulator(size),
            recording: size,
            viewer,
            layout: Layout::new(&notes, size, viewer),
            notes,
            zooms,
            end,
            writer: None,
            painted: None,
        }))
    }

    /// Tells if the terminal of the viewer is too small for the recording.
    pub fn is_cut_off(&self) -> bool {
        self.viewer.columns < self.recording.columns || self.viewer.rows < self.recording.rows
    }

    /// The time when the last annotation or the last zoom ends.
    pub fn end(&self) -> f64 {
        self.end
    }

    /// Goes back to the empty screen before the first output.
    pub fn restart(&mut self) {
        self.emulator = emulator(self.recording);
    }

    /// Lays the screen out again for a terminal of `viewer` columns and rows.
    /// The next paint clears the terminal and writes each cell.
    pub fn resize(&mut self, viewer: (u16, u16)) {
        self.viewer = Size::from(viewer);
        self.layout = Layout::new(&self.notes, self.recording, self.viewer);
        self.writer = None;
        self.painted = None;
    }

    /// Runs `data`, an output of the recording.
    pub fn feed(&mut self, data: &str) -> Result<()> {
        self.emulator.process_output(data)
    }

    /// The bytes that bring the terminal of the viewer from the last paint to
    /// the screen at `time`. The caller must feed the outputs up to `time`
    /// first.
    pub fn paint(&mut self, time: f64) -> String {
        if self.painted == Some(time) {
            return String::new();
        }
        self.painted = Some(time);
        let (target, cursor) = self.target(time);
        let mut bytes = String::new();
        let columns = self.viewer.columns;
        let writer = self.writer.get_or_insert_with(|| {
            bytes.push_str(EMPTY_SCREEN);
            Writer::from_screen(columns, vec![Glyph::BLANK; target.len()], false)
        });
        bytes.push_str(&writer.paint(&target, cursor));
        bytes
    }

    /// The cells of the terminal of the viewer at `time`, in row order, and the
    /// place of the cursor. The cursor is hidden when the recording hides it or
    /// an annotation covers it.
    fn target(&self, time: f64) -> (Vec<Glyph>, Option<(usize, usize)>) {
        let Size { columns, rows } = self.viewer;
        let mut target = vec![Glyph::BLANK; columns * rows];
        let view = self.zooms.view_at(time);
        let lines = target.chunks_mut(columns.max(1)).skip(self.layout.top);
        for ((line, cells), row) in lines.zip(self.emulator.get_grid()).zip(0..=u16::MAX) {
            for ((glyph, cell), column) in line.iter_mut().zip(cells).zip(0..=u16::MAX) {
                *glyph = self.glyph(cell, dim_at(&view, cells, (column, row)));
            }
        }

        let (column, row) = self.emulator.get_cursor_position();
        let row = row + self.layout.top;
        let mut cursor = (self.emulator.is_cursor_visible() && column < columns && row < rows)
            .then_some((column, row));
        let default_text = self.color(ColorSource::Default, self.emulator.foreground_override());
        let screen_color = self.emulator.background_override().unwrap_or(BLACK);
        for (note, place) in self.notes.iter().zip(&self.layout.boxes) {
            let opacity = opacity(note, time);
            if opacity <= 0.0 {
                continue;
            }
            let foreground = parse_color(&note.style.foreground);
            let background = parse_color(&note.style.background);
            for (at, ch) in place.cells(self.viewer) {
                if let Some(glyph) = target.get_mut(at.1 * columns + at.0) {
                    let from = mix(screen_color, BLACK, self.dim_under(&view, at));
                    let faded = |to| rgb(mix(from, to, opacity));
                    let look = NoteLook {
                        foreground: foreground.map_or(default_text, faded),
                        background: background.map(faded),
                    };
                    if look.put(ch, glyph) && cursor == Some(at) {
                        cursor = None;
                    }
                }
            }
        }
        (target, cursor)
    }

    /// The opacity of the black that `view` puts over the cell of the recording at
    /// `(column, row)` of the terminal of the viewer. A cell outside the recording
    /// has no dim.
    fn dim_under(&self, view: &View, (column, row): (usize, usize)) -> f64 {
        let dim = || {
            let row = row.checked_sub(self.layout.top)?;
            let cells = self.emulator.get_grid().get(row)?;
            cells.get(column)?;
            let at = (u16::try_from(column).ok()?, u16::try_from(row).ok()?);
            Some(dim_at(view, cells, at))
        };
        dim().unwrap_or(0.0)
    }

    /// The glyph of `cell` for the terminal of the viewer, under black at the
    /// opacity `dim`.
    ///
    /// The recording can set its default colors (OSC 10 and OSC 11) and the
    /// colors of its palette (OSC 4). The player does not send these sequences,
    /// because their colors would stay in the terminal of the viewer after the
    /// playback. Thus each cell that uses such a color gets it as a 24-bit
    /// color.
    ///
    /// A cell has no opacity, thus the dim mixes its two colors with black. The
    /// player does not know the colors of the terminal of the viewer. Thus a dim
    /// cell takes each color that the recording did not set from the theme of the
    /// emulator (decision D-1018-1). Its color then jumps at the start and at the
    /// end of the dim on a terminal with other colors.
    fn glyph(&self, cell: &Cell, dim: f64) -> Glyph {
        let mut glyph = glyph_of(cell);
        let look = &mut glyph.look;
        look.fg = self.color(cell.fg_source, self.emulator.foreground_override());
        look.bg = self.color(cell.bg_source, self.emulator.background_override());
        if dim > 0.0 {
            let theme = self.emulator.get_theme();
            let dimmed = |source, default| rgb(mix(rgb_of(source, default, theme), BLACK, dim));
            look.fg = dimmed(look.fg, theme.foreground);
            look.bg = dimmed(look.bg, theme.background);
        }
        glyph
    }

    /// The color `source` with the change that the recording made to it.
    /// `default` is the default color that the recording set.
    fn color(&self, source: ColorSource, default: Option<Color>) -> ColorSource {
        let set = match source {
            ColorSource::Default => default,
            ColorSource::Base(index) | ColorSource::Indexed(index) => {
                self.emulator.palette_override(index)
            }
            ColorSource::Rgb(..) => None,
        };
        set.map_or(source, rgb)
    }
}

/// An empty terminal of `size`.
fn emulator(size: Size) -> TerminalState {
    TerminalState::new(size.columns, size.rows, TerminalTheme::auto())
}

/// The source of a 24-bit color.
fn rgb((red, green, blue): Color) -> ColorSource {
    ColorSource::Rgb(red, green, blue)
}

/// The opacity of the black that `view` puts over the cell at `(column, row)`, which
/// is in the row `cells`.
///
/// A terminal gives the two cells of a wide character the look of the first one.
/// Thus each of the two cells gets the lower opacity of the two, and a zoom never
/// dims a cell of its region.
fn dim_at(view: &View, cells: &[Cell], (column, row): (u16, u16)) -> f64 {
    let dim = view.dim(column, row);
    let is_second = |at: u16| {
        cells
            .get(usize::from(at))
            .is_some_and(Cell::is_wide_continuation)
    };
    let other = if is_second(column) {
        column.checked_sub(1)
    } else {
        Some(column.saturating_add(1)).filter(|next| is_second(*next))
    };
    other.map_or(dim, |other| dim.min(view.dim(other, row)))
}

/// The value of the color `source` in `theme`. `default` is the default color of
/// the theme for the text or for the background.
///
/// A terminal shows the first 16 entries of its palette as its base colors, thus
/// the two forms of a base color have one value.
fn rgb_of(source: ColorSource, default: Color, theme: &TerminalTheme) -> Color {
    match source {
        ColorSource::Default => default,
        ColorSource::Base(index) | ColorSource::Indexed(index @ ..=15) => theme.get_color(index),
        ColorSource::Indexed(index) => TerminalTheme::get_256_color(index),
        ColorSource::Rgb(red, green, blue) => (red, green, blue),
    }
}

/// The color that is `part` of the way from `from` to `to`.
///
/// A cell has no opacity, thus a fade moves the colors of an annotation from
/// the default background of the screen. The keystroke HUD of `nle` does the
/// same. On a cell that a zoom dims, that background first gets the dim of the
/// cell.
fn mix(from: Color, to: Color, part: f64) -> Color {
    let channel =
        |from: u8, to: u8| to_channel(f64::from(from) + (f64::from(to) - f64::from(from)) * part);
    (
        channel(from.0, to.0),
        channel(from.1, to.1),
        channel(from.2, to.2),
    )
}

/// The colors of an annotation at one time.
struct NoteLook {
    foreground: ColorSource,
    /// `None` gives a text with no box.
    background: Option<ColorSource>,
}

impl NoteLook {
    /// Puts `ch` of the annotation over `glyph`, and tells if it covers the
    /// cell. A space of a text with no box covers nothing.
    fn put(&self, ch: char, glyph: &mut Glyph) -> bool {
        if self.background.is_none() && ch == ' ' {
            return false;
        }
        let under = glyph.look;
        // A reverse cell shows its text color as its background. Thus a text
        // with no box stays reverse there.
        let reverse = self.background.is_none() && under.reverse;
        let (fg, bg) = if reverse {
            (under.fg, self.foreground)
        } else {
            (self.foreground, self.background.unwrap_or(under.bg))
        };
        let look = Look {
            fg,
            bg,
            reverse,
            ..Look::default()
        };
        *glyph = Glyph { ch, look };
        true
    }
}

/// Where the recording and its annotations go on the terminal of the viewer.
///
/// The recording starts at the left edge. It has blank rows above it only when
/// an annotation above it fits there. The layout counts each annotation at each
/// time, thus the recording never moves during a playback.
struct Layout {
    /// The row of the top edge of the recording.
    top: usize,
    /// The box of each annotation, in the order of the annotations.
    boxes: Vec<NoteBox>,
}

impl Layout {
    /// The layout of `notes` for a `recording` on the terminal of the `viewer`.
    ///
    /// An annotation above or below goes outside the recording when the viewer
    /// has rows for all of its lines there. The annotations above get their
    /// rows first. Each other annotation goes over the top rows or over the
    /// bottom rows of the recording.
    fn new(notes: &[TextAnnotation], recording: Size, viewer: Size) -> Self {
        let mut boxes: Vec<NoteBox> = notes
            .iter()
            .map(|note| NoteBox::new(note, recording, viewer))
            .collect();
        let room = viewer.rows.saturating_sub(recording.rows);
        let top = notes
            .iter()
            .zip(&boxes)
            .filter(|(note, _)| matches!(note.position, AnnotationPosition::Above))
            .map(|(_, place)| place.lines.len())
            .filter(|lines| *lines <= room)
            .max()
            .unwrap_or(0);
        let bottom = (top + recording.rows).min(viewer.rows);
        for (note, place) in notes.iter().zip(&mut boxes) {
            let lines = place.lines.len();
            place.top = match note.position {
                AnnotationPosition::Above => top.checked_sub(lines).unwrap_or(top),
                AnnotationPosition::Below if lines <= viewer.rows - bottom => bottom,
                AnnotationPosition::Below => bottom.saturating_sub(lines).max(top),
                AnnotationPosition::Overlay { .. } => top + place.top,
            };
        }
        Self { top, boxes }
    }
}

/// The box of an annotation on the terminal of the viewer.
struct NoteBox {
    /// The column of the left edge.
    left: usize,
    /// The row of the top edge.
    top: usize,
    /// The characters of each line, with the blanks up to the right edge.
    lines: Vec<Vec<char>>,
}

impl NoteBox {
    /// The box of `note` for a `recording` on the terminal of the `viewer`.
    ///
    /// The row of an overlay counts from the top edge of the recording, and the
    /// row of each other annotation is 0. [`Layout::new`] sets the row on the
    /// terminal of the viewer.
    ///
    /// An overlay at a cell outside the recording goes to the last column or to
    /// the last row. Each other annotation goes to the middle of the recording.
    fn new(note: &TextAnnotation, recording: Size, viewer: Size) -> Self {
        let visible_columns = recording.columns.min(viewer.columns);
        let lines_from = |left: usize| {
            lines_of(
                &note.text,
                visible_columns.saturating_sub(left),
                viewer.columns.saturating_sub(left),
            )
        };
        if let AnnotationPosition::Overlay { row, column } = note.position {
            let left = usize::from(column).min(recording.columns.saturating_sub(1));
            Self {
                left,
                top: usize::from(row).min(recording.rows.saturating_sub(1)),
                lines: lines_from(left),
            }
        } else {
            let lines = lines_from(0);
            let width = lines.first().map_or(0, Vec::len);
            Self {
                left: visible_columns.saturating_sub(width) / 2,
                top: 0,
                lines,
            }
        }
    }

    /// Each cell of the box that is on the terminal of the `viewer`, as its
    /// `(column, row)` place and its character.
    fn cells(&self, viewer: Size) -> impl Iterator<Item = ((usize, usize), char)> + '_ {
        (self.top..viewer.rows)
            .zip(&self.lines)
            .flat_map(move |(row, line)| {
                (self.left..viewer.columns)
                    .zip(line)
                    .map(move |(column, ch)| ((column, row), *ch))
            })
    }
}

/// The characters of the lines of `text`, which [`wrapped_lines`] wraps. A wide
/// character has a continuation after it, and each line has the width of the
/// longest one.
fn lines_of(text: &str, to_terminal_edge: usize, to_viewer_edge: usize) -> Vec<Vec<char>> {
    let lines = wrapped_lines(text, to_terminal_edge, to_viewer_edge);
    let width = lines.iter().map(|line| columns_of(line)).max().unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            let mut cells = Vec::with_capacity(width);
            for ch in line.chars() {
                cells.push(ch);
                if ch.width() == Some(2) {
                    cells.push(WIDE_CONTINUATION);
                }
            }
            cells.resize(width, ' ');
            cells
        })
        .collect()
}
