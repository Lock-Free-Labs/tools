
// The rules of the cursor that the player and the video share. They come from the
// emulator and from the draw of the video, thus this script holds no copy of them.
// `settings` has the values of each setting of the private OSC sequence, and
// `colors` has the CSS color of each cursor color in the recording.
const CURSOR_RULES = {{ cursor_rules | safe }};

// The shapes of DECSCUSR, in its order. Each shape has a number that blinks, and
// then a number that is steady.
const CURSOR_STYLES = ['block', 'underline', 'bar'];

// The channels of `below` with the channels `above` over them. `part` is the opacity
// of `above`.
function mixColors(below, above, part) {
    return below.map((channel, index) => channel + (above[index] - channel) * part);
}

// The channels of `below` with the computed CSS color `above` over them.
function paintOver(below, above) {
    const [red, green, blue, opacity = 1] = above.match(/[0-9.]+/g).map(Number);
    return mixColors(below, [red, green, blue], opacity);
}

// The channels of a color `#rrggbb`.
function channelsOf(color) {
    return [1, 3, 5].map((start) => parseInt(color.slice(start, start + 2), 16));
}

// How different two colors are: the sum of the differences of their channels.
function colorDistance(one, other) {
    return one.reduce((sum, channel, index) => sum + Math.abs(channel - other[index]), 0);
}

// The cursor of the recording. This class reads the sequences that set the look of the
// cursor, as the emulator of the video does. xterm.js only marks the cell of the cursor,
// and the style sheet draws the cursor in it. This class gives each value to the style
// sheet: a word as an attribute `data-cursor-…` of `host`, and a number as a property
// `--cursor-…`. It also gives the style sheet the colors of the cell of the cursor.
class Cursor {
    constructor(terminal, host) {
        this.terminal = terminal;
        this.host = host;
        // The color that the recording sets, or null.
        this.color = null;
        this.settings = new Map(Object.entries(CURSOR_RULES.settings));
        this.colors = new Map(Object.entries(CURSOR_RULES.colors));
        this.readSequences(terminal.parser);
        this.markWideCharacters(terminal._core._renderService._renderer.value._rowFactory);
        this.reset();
        // xterm.js makes the elements of a row again each time that it draws the row.
        new MutationObserver(() => this.draw())
            .observe(terminal.element, { childList: true, subtree: true });
    }

    // Each handler that gives `false` lets xterm.js obey the sequence too.
    readSequences(parser) {
        const reset = () => {
            this.reset();
            return false;
        };
        parser.registerEscHandler({ final: 'c' }, reset);
        parser.registerCsiHandler({ intermediates: '!', final: 'p' }, reset);
        parser.registerCsiHandler({ intermediates: '"', final: 'p' }, ([level]) => {
            const [first, last] = CURSOR_RULES.soft_reset_levels;
            return level >= first && level <= last ? reset() : false;
        });
        parser.registerCsiHandler({ intermediates: ' ', final: 'q' }, ([style]) => {
            // 0 is the same as 1.
            const index = Math.max(style, 1) - 1;
            if (index < 2 * CURSOR_STYLES.length) {
                this.setAttribute('style', CURSOR_STYLES[Math.floor(index / 2)]);
                this.setAttribute('blink', index % 2 === 0);
            }
            // xterm.js must keep its own shape, which changes no color of the cell.
            return true;
        });
        for (const [final, blink] of [['h', true], ['l', false]]) {
            parser.registerCsiHandler({ prefix: '?', final }, (modes) => {
                if (modes.includes(12)) this.setAttribute('blink', blink);
                return false;
            });
        }
        // OSC 10 and OSC 11 can hold a list of colors, with the cursor color in it.
        for (const [number, place] of [[10, 2], [11, 1], [12, 0]]) {
            parser.registerOscHandler(number, (data) => {
                this.color = this.colors.get(data.split(';')[place]) ?? this.color;
                return false;
            });
        }
        parser.registerOscHandler(112, () => {
            this.color = null;
            return false;
        });
        parser.registerOscHandler(Number(CURSOR_RULES.osc_number), (data) => {
            if (data === '') this.resetSettings();
            for (const field of data.split(';')) {
                const [name, ...value] = field.split('=');
                this.set(name, value.join('='));
            }
            return true;
        });
    }

    // Show the cursor, and give it the look that it has in a new terminal. The color
    // stays, as in xterm.
    reset() {
        // xterm.js 5.3.0 shows a hidden cursor at DECSTR, but not at RIS or at DECSCL.
        // It has no public function for this step.
        this.terminal._core.coreService.isCursorHidden = false;
        this.setAttribute('style', CURSOR_STYLES[0]);
        this.setAttribute('blink', false);
        this.resetSettings();
    }

    resetSettings() {
        for (const [name, rule] of this.settings) this.set(name, rule.default);
    }

    // Give the setting `name` the value that the text `value` holds. A name that is not
    // known and a value that the setting does not have change nothing.
    set(name, value) {
        const rule = this.settings.get(name);
        if (!rule) return;
        if (rule.words) {
            if (rule.words.includes(value)) this.setAttribute(name, value);
            return;
        }
        const number = /^[0-9]+(\.[0-9]+)?$/.test(value) ? Number(value) : NaN;
        if (number >= rule.min && number <= rule.max) {
            this.host.style.setProperty(`--cursor-${name}`, number);
        }
    }

    setAttribute(name, value) {
        this.host.setAttribute(`data-cursor-${name}`, value);
    }

    // xterm.js 5.3.0 makes one element for the two cells of a wide character, and it
    // marks that element only for a cursor on the first cell. Mark it for the second
    // cell too.
    markWideCharacters(rowFactory) {
        const createRow = rowFactory.createRow.bind(rowFactory);
        rowFactory.createRow = (line, row, isCursorRow, style, inactiveStyle, cursorX, ...sizes) => {
            const marked = line.getWidth(cursorX) === 0 ? cursorX - 1 : cursorX;
            return createRow(line, row, isCursorRow, style, inactiveStyle, marked, ...sizes);
        };
    }

    // Give the cell of the cursor what the style sheet cannot read from it: its
    // character, its width, and the colors of the cursor on it. A cursor with no color
    // of its own has the text color of the cell.
    draw() {
        const { element } = this.terminal;
        const cell = element.querySelector('.xterm-cursor');
        if (!cell) return;
        const screen = getComputedStyle(element.querySelector('.xterm-viewport')).backgroundColor;
        // Read each value before the first change, thus the browser computes them once.
        const { width, color: textColor, backgroundColor } = getComputedStyle(cell);
        const background = paintOver(paintOver([0, 0, 0], screen), backgroundColor);
        const text = paintOver(background, textColor);
        const color = this.color === null ? text : channelsOf(this.color);
        const opacity = Number(this.host.style.getPropertyValue('--cursor-opacity'));
        // The color of the cell with the cursor on it. The character on that ground has
        // the background color of the cell. On a light cursor, it keeps its text color,
        // if that color has more contrast to the ground.
        const ground = mixColors(background, color, opacity);
        const keepsTextColor = opacity < CURSOR_RULES.text_color_opacity
            && colorDistance(text, ground) > colorDistance(background, ground);
        let character = keepsTextColor ? text : background;
        // A blank cell can have an underline, and the cursor goes over it. xterm.js
        // writes such a cell as a no-break space.
        if ([' ', '\u00a0'].includes(cell.textContent)) {
            character = mixColors(text, color, opacity);
        }
        cell.dataset.character = cell.textContent;
        cell.style.setProperty('--cursor-width', width);
        for (const [name, channels] of Object.entries({ color, ground, character })) {
            cell.style.setProperty(`--cursor-${name}`, `rgb(${channels.map(Math.round).join(', ')})`);
        }
    }
}
