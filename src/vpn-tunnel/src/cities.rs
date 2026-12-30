/// Gluetun-supported ProtonVPN US cities.
///
/// Source: <https://github.com/qdm12/gluetun-wiki/blob/main/setup/providers/protonvpn.md>
/// Last updated: 2026-03-29
pub const PROTONVPN_US_CITIES: &[&str] = &[
    "Ashburn",
    "Atlanta",
    "Boston",
    "Charlotte",
    "Chicago",
    "Columbus",
    "Dallas",
    "Denver",
    "Detroit",
    "Honolulu",
    "Houston",
    "Jacksonville",
    "Kansas City",
    "Las Vegas",
    "Los Angeles",
    "Manassas",
    "Miami",
    "Minneapolis",
    "Nashville",
    "New York City",
    "Newark",
    "Oklahoma City",
    "Omaha",
    "Philadelphia",
    "Phoenix",
    "Portland",
    "Richmond",
    "Sacramento",
    "Salt Lake City",
    "San Diego",
    "San Francisco",
    "San Jose",
    "Seattle",
    "Secaucus",
    "St Louis",
    "Tampa",
    "Washington DC",
];

/// Check if a city name is valid (case-insensitive).
pub fn is_valid_city(city: &str) -> bool {
    let lower = city.to_lowercase();
    PROTONVPN_US_CITIES
        .iter()
        .any(|c| c.to_lowercase() == lower)
}

/// Get the canonical (properly cased) city name.
pub fn canonical_city(city: &str) -> Option<&'static str> {
    let lower = city.to_lowercase();
    PROTONVPN_US_CITIES
        .iter()
        .find(|c| c.to_lowercase() == lower)
        .copied()
}

/// Suggest similar city names for typo correction.
pub fn suggest_cities(input: &str) -> Vec<&'static str> {
    let lower = input.to_lowercase();
    PROTONVPN_US_CITIES
        .iter()
        .filter(|c| {
            let cl = c.to_lowercase();
            cl.contains(&lower) || lower.contains(&cl) || levenshtein(&lower, &cl) <= 3
        })
        .copied()
        .collect()
}

/// Simple Levenshtein distance for typo suggestions.
fn levenshtein(a: &str, b: &str) -> usize {
    let b_chars: Vec<char> = b.chars().collect();

    // Each value is the distance between the part of `a` that the loop read and
    // the first characters of `b`: none of them, then one, and so on.
    let mut row: Vec<usize> = (0..=b_chars.len()).collect();

    for (read, a_char) in a.chars().enumerate() {
        // The value above and to the left of the next one, and the value to the
        // left of it.
        let mut corner = read;
        let mut left = read + 1;
        let mut next = vec![left];
        for (&b_char, &above) in b_chars.iter().zip(row.iter().skip(1)) {
            let cost = usize::from(a_char != b_char);
            left = (above + 1).min(left + 1).min(corner + cost);
            corner = above;
            next.push(left);
        }
        row = next;
    }

    row.last().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_cities() {
        assert!(is_valid_city("Secaucus"));
        assert!(is_valid_city("secaucus"));
        assert!(is_valid_city("New York City"));
        assert!(is_valid_city("new york city"));
    }

    #[test]
    fn invalid_cities() {
        assert!(!is_valid_city("Atlantis"));
        assert!(!is_valid_city(""));
        assert!(!is_valid_city("Moon Base Alpha"));
    }

    #[test]
    fn canonical_returns_proper_case() {
        assert_eq!(canonical_city("secaucus"), Some("Secaucus"));
        assert_eq!(canonical_city("new york city"), Some("New York City"));
        assert_eq!(canonical_city("nope"), None);
    }

    /// The count of the edits between two words, for each kind of edit, for an
    /// empty word, and for a word whose characters take more than one byte.
    #[test]
    fn the_distance_counts_the_edits() {
        assert_eq!(levenshtein("", ""), 0);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("abc", ""), 3);
        assert_eq!(levenshtein("abc", "abc"), 0);
        assert_eq!(levenshtein("abc", "abd"), 1);
        assert_eq!(levenshtein("abc", "abcd"), 1);
        assert_eq!(levenshtein("bcd", "abcd"), 1);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("saturday", "sunday"), 3);
        assert_eq!(levenshtein("日本語", "日本"), 1);
    }

    #[test]
    fn suggestions_for_typos() {
        let suggestions = suggest_cities("seacaucus");
        assert!(suggestions.contains(&"Secaucus"));

        let suggestions = suggest_cities("san");
        assert!(suggestions.contains(&"San Diego"));
        assert!(suggestions.contains(&"San Francisco"));
        assert!(suggestions.contains(&"San Jose"));
    }
}
