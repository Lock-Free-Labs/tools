//! The text of a color in a color sequence, for example in OSC 12.

use crate::color_names::named_color;

/// The color that `spec` gives, or `None` when it gives none.
///
/// This function reads a color as XParseColor of X11 does: `#` and then the digits
/// of the three channels, `rgb:` and then the channels with a `/` between them, or a
/// color name. Each channel has 1 to 4 hexadecimal digits. After a `#`, the three
/// channels have the same number of digits.
pub fn parse_color_spec(spec: &str) -> Option<(u8, u8, u8)> {
    let spec = spec.trim();
    let chars: Vec<char> = spec.chars().collect();
    if let Some(digits) = chars.strip_prefix(&['#']) {
        if digits.is_empty() || !digits.len().is_multiple_of(3) {
            return None;
        }
        // The digits are the high bits of the channel, thus `f` is 0xf0.
        let channel = |digits: &[char]| channel_of(digits, '0');
        return color_of(digits.chunks(digits.len() / 3).map(channel));
    }
    let (prefix, channels) = chars.split_at_checked(4).unwrap_or_default();
    if String::from_iter(prefix).eq_ignore_ascii_case("rgb:") {
        // The digits are a part of the largest value, thus `f` is 0xff.
        let channel = |digits: &[char]| channel_of(digits, *digits.first()?);
        return color_of(channels.split(|c| *c == '/').map(channel));
    }
    named_color(spec)
}

/// The value of a color channel with 1 to 4 hexadecimal `digits`: its first two
/// digits. `second` is the second digit of a channel that has only one.
fn channel_of(digits: &[char], second: char) -> Option<u8> {
    if digits.len() > 4 || !digits.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    let pair = [*digits.first()?, *digits.get(1).unwrap_or(&second)];
    u8::from_str_radix(&String::from_iter(pair), 16).ok()
}

/// The color with these `channels`, or `None` when they are not three correct ones.
fn color_of(channels: impl Iterator<Item = Option<u8>>) -> Option<(u8, u8, u8)> {
    match channels.collect::<Option<Vec<u8>>>()?.as_slice() {
        [red, green, blue] => Some((*red, *green, *blue)),
        _ => None,
    }
}
