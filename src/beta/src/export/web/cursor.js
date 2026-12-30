
// The rules of the cursor that the player and the video share. They come from the
// emulator and from the draw of the video, thus this script holds no copy of them.
// `settings` has the values of each setting of the private OSC sequence, and
// `colors` has the CSS color of each cursor color in the recording.
const CURSOR_RULES = {{ cursor_rules | safe }};

// The shapes of DECSCUSR, in its order. Each shape has a number that blinks, and
// then a number that is steady.
const CURSOR_STYLES = ['block', 'underline', 'bar'];

// The cursor of the recording. This class reads the sequences that set the look of the
// cursor, as the emulator of the video does. It gives each value to the style sheet:
// a word as an attribute `data-cursor-…` of `host`, and a number as a property
// `--cursor-…`.
class Cursor {
    constructor(terminal, host) {
        this.host = host;
        // The color that the recording sets, or null.
        this.color = null;
        this.settings = new Map(Object.entries(CURSOR_RULES.settings));
        this.colors = new Map(Object.entries(CURSOR_RULES.colors));
        this.readSequences(terminal.parser);
        this.reset();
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
            return false;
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

    // Give the cursor the look that it has in a new terminal. The color stays, as in
    // xterm.
    reset() {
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
}
