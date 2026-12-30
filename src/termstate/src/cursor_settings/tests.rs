//! Tests of the private OSC sequence of the cursor settings.

use super::{
    sequence, BlinkRate, Change, CursorSettings, Opacity, Rule, Setting, Values, BLINK_RATE,
    OSC_NUMBER, RESET, RULES,
};

/// The rate of `blinks` for each second.
fn rate(blinks: f64) -> BlinkRate {
    BlinkRate::new(blinks).unwrap_or_else(|| panic!("{blinks} is a rate"))
}

/// The settings after the OSC sequence with `text`, from a start at a rate of 3.
fn settings_after(text: &str) -> CursorSettings {
    let mut settings = CursorSettings {
        blink_rate: rate(3.0),
        ..CursorSettings::default()
    };
    Change::parse(text)
        .unwrap_or_else(|| panic!("{text:?} is the private sequence"))
        .apply_to(&mut settings);
    settings
}

/// The text of `sequence` between its introducer and its ST.
fn text_of(sequence: &str) -> &str {
    sequence
        .strip_prefix("\x1b]")
        .and_then(|rest| rest.strip_suffix("\x1b\\"))
        .unwrap_or_else(|| panic!("{sequence:?} is one OSC sequence with an ST"))
}

#[test]
fn a_blink_rate_is_from_a_tenth_to_ten_blinks_for_each_second() {
    for blinks in [0.1, 0.5, 1.0, 2.5, 10.0] {
        assert!(BlinkRate::new(blinks).is_some(), "{blinks}");
    }
    for blinks in [
        0.0,
        -1.0,
        0.099,
        10.001,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ] {
        assert_eq!(BlinkRate::new(blinks), None, "{blinks}");
    }
}

#[test]
fn the_default_rate_is_one_blink_for_each_second() {
    assert_eq!(BlinkRate::default(), rate(1.0));
    assert_eq!(rate(2.5).get().to_bits(), 2.5_f64.to_bits());
}

#[test]
fn the_sequence_of_a_rate_gives_that_rate_back() {
    let sequence_at = |blinks| sequence(&[Setting::BlinkRate(rate(blinks))]);
    assert_eq!(sequence_at(2.5), "\x1b]7990;blink-rate=2.5\x1b\\");
    // The default is written too, because it replaces a rate before it.
    assert_eq!(sequence_at(1.0), "\x1b]7990;blink-rate=1\x1b\\");
    for blinks in [0.1, 1.0 / 3.0, 1.0, 2.5, 9.999_999_999, 10.0] {
        let sequence = sequence_at(blinks);
        assert_eq!(
            settings_after(text_of(&sequence)).blink_rate,
            rate(blinks),
            "{sequence:?}"
        );
    }
}

#[test]
fn the_sequence_of_the_settings_holds_each_setting_that_is_not_the_default() {
    assert_eq!(CursorSettings::default().sequence(), "");
    let settings = CursorSettings {
        blink_rate: rate(0.5),
        ..CursorSettings::default()
    };
    assert_eq!(settings.sequence(), "\x1b]7990;blink-rate=0.5\x1b\\");
}

#[test]
fn a_sequence_with_no_field_sets_each_setting_back() {
    for text in [text_of(RESET), OSC_NUMBER, "7990;"] {
        assert_eq!(settings_after(text), CursorSettings::default(), "{text:?}");
    }
}

#[test]
fn a_different_osc_sequence_is_not_a_change() {
    for text in [
        "",
        "12;#ff0000",
        "799;blink-rate=2",
        "79901;blink-rate=2",
        "7990blink-rate=2",
        "日本語;blink-rate=2",
    ] {
        assert_eq!(Change::parse(text), None, "{text:?}");
    }
}

#[test]
fn a_value_that_is_not_a_rate_changes_nothing() {
    for value in [
        "",
        "0",
        "0.09",
        "10.1",
        "-1",
        "+2",
        "1e0",
        "2.",
        ".5",
        "2.5.1",
        " 2",
        "2 ",
        "0x2",
        "inf",
        "NaN",
        "fast",
        "日本語",
        "２",
    ] {
        assert_eq!(
            settings_after(&format!("7990;blink-rate={value}")).blink_rate,
            rate(3.0),
            "{value:?}"
        );
    }
}

#[test]
fn a_field_that_the_reader_does_not_know_does_not_stop_the_other_fields() {
    // A later version can add a setting to the same sequence.
    for text in [
        "7990;tilt=45;opacity;blink-rate=2;trail=long;日本=語",
        "7990;;blink-rate;blink-rate=2",
        "7990;blink-rate=2;blink-rate=fast",
        // The last field of a name counts.
        "7990;blink-rate=5;blink-rate=2",
    ] {
        assert_eq!(settings_after(text).blink_rate, rate(2.0), "{text:?}");
    }
    assert_eq!(settings_after("7990;tilt=45"), settings_after("7990;tilt"));
}

#[test]
fn a_removed_field_leaves_the_other_fields_and_never_a_reset() {
    for (text, expected) in [
        ("7990;blink-rate=2", Some("")),
        ("7990;blink-rate=2;blink-rate=fast", Some("")),
        (
            "7990;opacity=0.5;blink-rate=2;日本=語",
            Some("\x1b]7990;opacity=0.5;日本=語\x07"),
        ),
        // An empty field says nothing, and alone it is the text of the reset.
        ("7990;blink-rate=3;", Some("")),
        ("7990;;blink-rate=3", Some("")),
        (
            "7990;;blink-rate=3;;opacity=1",
            Some("\x1b]7990;opacity=1\x07"),
        ),
        // The change has no such field.
        ("7990;opacity=0.5", None),
        ("7990;;opacity=0.5;", None),
        ("7990;blink-rate-2=5;blink-rate", None),
        ("7990", None),
    ] {
        let change = Change::parse(text).unwrap_or_else(|| panic!("{text:?} is a change"));
        assert_eq!(
            change.without(&[BLINK_RATE], "\x07").as_deref(),
            expected,
            "{text:?}"
        );
    }
}

/// Each word setting and each number setting with the values that it has. The
/// first value is the default.
const VALUES: [(&str, &[&str]); 7] = [
    ("shape", &["standard", "rounded-block", "circle"]),
    ("size", &["thin", "half", "full"]),
    ("fill", &["filled", "outline"]),
    ("opacity", &["1", "0", "0.25"]),
    ("effect", &["none", "glow", "shadow"]),
    ("blink-style", &["hard", "smooth"]),
    ("animation", &["none", "pulse", "bounce"]),
];

/// The sequence that brings a new terminal to the settings after `text`.
fn sequence_after(text: &str) -> String {
    let mut settings = CursorSettings::default();
    Change::parse(text)
        .unwrap_or_else(|| panic!("{text:?} is the private sequence"))
        .apply_to(&mut settings);
    settings.sequence()
}

#[test]
fn each_setting_keeps_its_value_and_no_field_holds_a_default() {
    for (name, values) in VALUES {
        for (index, value) in values.iter().enumerate() {
            let field = format!("{name}={value}");
            let expected = if index == 0 {
                String::new()
            } else {
                format!("\x1b]7990;{field}\x1b\\")
            };
            assert_eq!(sequence_after(&format!("7990;{field}")), expected);
        }
    }
}

#[test]
fn an_opacity_of_minus_zero_is_an_opacity_of_zero() {
    // No reader knows a number with a sign, thus the sequence must not hold one.
    let zero = Opacity::new(-0.0).expect("an opacity");
    let sequence = sequence(&[Setting::Opacity(zero)]);
    assert_eq!(sequence, "\x1b]7990;opacity=0\x1b\\");
    assert_eq!(settings_after(text_of(&sequence)).opacity, zero);
}

#[test]
fn a_value_that_a_setting_does_not_have_changes_nothing() {
    for (name, values) in VALUES {
        let last = values.last().expect("a value");
        for value in [
            "",
            "x",
            "THIN",
            " none",
            "日本語",
            "-0.5",
            "1.5",
            ".5",
            "NaN",
        ] {
            assert_eq!(
                sequence_after(&format!("7990;{name}={last};{name}={value}")),
                format!("\x1b]7990;{name}={last}\x1b\\"),
                "{name}={value}"
            );
        }
    }
}

#[test]
fn one_sequence_holds_all_of_the_settings_and_the_reset_sets_each_one_back() {
    let fields: Vec<String> = VALUES
        .iter()
        .map(|(name, values)| format!("{name}={}", values.last().expect("a value")))
        .chain([String::from("blink-rate=2")])
        .collect();
    let all = format!("7990;{}", fields.join(";"));
    let mut settings = CursorSettings::default();
    let mut apply = |text: &str| {
        Change::parse(text)
            .expect("the private sequence")
            .apply_to(&mut settings);
        settings.sequence()
    };

    let sequence = apply(&all);
    for field in &fields {
        assert!(sequence.contains(field.as_str()), "{field}: {sequence:?}");
    }
    assert_eq!(apply("7990"), "");
}

#[test]
fn the_rules_give_the_name_and_the_values_of_each_setting() {
    let words = |name, words| Rule {
        name,
        values: Values::Words(words),
    };
    let number = |name, min, max| Rule {
        name,
        values: Values::Number {
            min,
            max,
            default: 1.0,
        },
    };
    let expected = [
        words("shape", &["standard", "rounded-block", "circle"]),
        words("size", &["thin", "half", "full"]),
        words("fill", &["filled", "outline"]),
        number("opacity", 0.0, 1.0),
        words("effect", &["none", "glow", "shadow"]),
        number("blink-rate", 0.1, 10.0),
        words("blink-style", &["hard", "smooth"]),
        words("animation", &["none", "pulse", "bounce"]),
    ];
    assert_eq!(RULES, expected);
}

#[test]
fn a_reader_of_the_sequence_knows_each_value_of_the_rules_and_its_default() {
    assert_eq!(RULES.len(), CursorSettings::default().all().count());
    for (rule, default) in RULES.iter().zip(CursorSettings::default().all()) {
        let values: Vec<String> = match rule.values {
            Values::Words(words) => words.iter().map(ToString::to_string).collect(),
            Values::Number { min, max, default } => [default, min, max]
                .iter()
                .map(ToString::to_string)
                .collect(),
        };
        let settings: Vec<Setting> = values
            .iter()
            .map(|value| {
                Setting::read(rule.name, value)
                    .unwrap_or_else(|| panic!("{} has no value {value}", rule.name))
            })
            .collect();
        assert_eq!(settings.first(), Some(&default), "{}", rule.name);
    }
}
