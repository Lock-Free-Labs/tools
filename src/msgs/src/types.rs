use jiff::{
    tz::{Offset, TimeZone},
    Timestamp,
};
use serde::{Deserialize, Serialize, Serializer};
use specta::{datatype::DataType, Generics, Type, TypeCollection};

/// An instant, with the UTC offset of a zone at that instant.
///
/// The page and an export file get it as RFC 3339 text, for example
/// `2024-07-15T10:30:00-04:00`. `new Date()` of JavaScript reads this text. It cannot
/// read the text of a [`jiff::ZonedDateTime`], which ends with the name of the zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDate {
    at: Timestamp,
    offset: Offset,
}

#[cfg(test)]
impl LocalDate {
    /// The instant, with no offset.
    pub fn timestamp(self) -> Timestamp {
        self.at
    }
}

impl Serialize for LocalDate {
    /// Writes `Z` for an offset of zero, and each other offset as hours and minutes.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.offset == Offset::UTC {
            serializer.collect_str(&self.at)
        } else {
            serializer.collect_str(&self.at.display_with_offset(self.offset))
        }
    }
}

/// The page gets a `string`.
impl Type for LocalDate {
    fn inline(type_map: &mut TypeCollection, generics: Generics) -> DataType {
        String::inline(type_map, generics)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Conversation {
    pub chat_id: i64,
    pub chat_identifier: String,
    pub display_name: Option<String>,
    pub is_group: bool,
    pub participants: Vec<String>,
    pub last_message_date: Option<LocalDate>,
    pub last_message_preview: String,
    pub message_count: i64,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Message {
    pub message_id: i64,
    pub text: Option<String>,
    pub sender: String,
    pub is_from_me: bool,
    pub date: Option<LocalDate>,
    pub date_read: Option<LocalDate>,
    pub is_audio: bool,
    pub attachments: Vec<AttachmentInfo>,
    pub reply_to_guid: Option<String>,
    pub associated_emoji: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AttachmentInfo {
    pub attachment_id: i64,
    pub filename: Option<String>,
    pub mime_type: Option<String>,
    pub total_bytes: i64,
    pub transfer_name: Option<String>,
    pub is_sticker: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct SearchResult {
    pub message: Message,
    pub conversation: Conversation,
    pub context_before: Vec<Message>,
    pub context_after: Vec<Message>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ExportResult {
    pub export_path: String,
    pub message_count: i64,
    pub attachment_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct DbStatus {
    pub accessible: bool,
    pub message_count: Option<i64>,
    pub error: Option<String>,
}

/// Convert Apple Core Data timestamp (nanoseconds since 2001-01-01) to a date in
/// the zone of the reader.
pub fn apple_timestamp_to_datetime(apple_ns: i64) -> Option<LocalDate> {
    apple_timestamp_in_zone(apple_ns, &clocktext::system_zone())
}

/// Convert Apple Core Data timestamp (nanoseconds since 2001-01-01) to a date in
/// `zone`.
///
/// Each date gets the UTC offset of `zone` at that date, not the offset of
/// now. Thus a summer date keeps its summer offset in winter, and a date near
/// midnight keeps its own local date.
pub fn apple_timestamp_in_zone(apple_ns: i64, zone: &TimeZone) -> Option<LocalDate> {
    if apple_ns == 0 {
        return None;
    }
    let unix_seconds = apple_ns / 1_000_000_000 + 978_307_200;
    let at = Timestamp::from_second(unix_seconds).ok()?;
    let offset = zone.to_offset(at);
    Some(LocalDate { at, offset })
}

/// Truncate a string to max_chars characters, appending "..." if truncated.
/// Uses chars() for UTF-8 safety per repo guidelines.
pub fn truncate_preview(s: &str, max_chars: usize) -> String {
    let char_count = s.chars().count();
    if char_count <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{truncated}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apple_timestamp_zero_returns_none() {
        assert!(apple_timestamp_to_datetime(0).is_none());
    }

    #[test]
    fn test_apple_timestamp_known_value() {
        // 2024-01-15 12:00:00 UTC is Unix 1_705_320_000. The Apple epoch
        // (2001-01-01 00:00:00 UTC) is Unix 978_307_200. The difference is
        // 727_012_800 seconds. Noon UTC keeps the UTC date 2024-01-15.
        let ns = 727_012_800_i64 * 1_000_000_000;
        let date = apple_timestamp_to_datetime(ns).unwrap();
        // The instant has no zone, thus the check is the same in each zone.
        assert_eq!(date.timestamp().to_string(), "2024-01-15T12:00:00Z");
    }

    /// The Apple date of the instant that `utc` gives as RFC 3339 text.
    fn apple_ns_at(utc: &str) -> i64 {
        let instant: Timestamp = utc.parse().expect("RFC 3339 instant");
        crate::test_fixture::apple_ns(instant.as_second(), 0)
    }

    /// The JSON of the date of the instant `utc` in the zone with the name `zone`.
    fn json_in(utc: &str, zone: &str) -> String {
        let zone = TimeZone::get(zone)
            .expect("the time zone database of the system holds the zone: install tzdata");
        serde_json::to_string(&apple_timestamp_in_zone(apple_ns_at(utc), &zone)).expect("serialize")
    }

    /// A zone with summer time.
    const NEW_YORK: &str = "America/New_York";

    #[test]
    fn a_date_near_midnight_keeps_its_own_local_date() {
        // 00:30 on 16 July in New York. With the winter offset, it reads
        // 23:30 on 15 July.
        assert_eq!(
            json_in("2024-07-16T04:30:00Z", NEW_YORK),
            r#""2024-07-16T00:30:00-04:00""#
        );
        // 23:30 on 15 January in New York. With the summer offset, it reads
        // 00:30 on 16 January.
        assert_eq!(
            json_in("2024-01-16T04:30:00Z", NEW_YORK),
            r#""2024-01-15T23:30:00-05:00""#
        );
    }

    /// `new Date()` of the page and a reader of an export file read this text. It ends
    /// with the offset, and never with the name of the zone.
    #[test]
    fn the_json_of_a_date_ends_with_the_offset_of_that_date() {
        for (utc, json) in [
            // Summer, and then winter.
            ("2024-07-15T14:30:00Z", r#""2024-07-15T10:30:00-04:00""#),
            ("2024-01-15T14:30:00Z", r#""2024-01-15T09:30:00-05:00""#),
            // Before the zones, the offset was -4:56:02. The text rounds it.
            ("1800-01-01T12:00:00Z", r#""1800-01-01T07:03:58-04:56""#),
        ] {
            assert_eq!(json_in(utc, NEW_YORK), json, "{utc}");
        }
    }

    /// The clocks of London show UTC in winter.
    #[test]
    fn the_json_of_a_date_with_no_offset_ends_with_z() {
        assert_eq!(
            json_in("2024-01-15T14:30:00Z", "Europe/London"),
            r#""2024-01-15T14:30:00Z""#
        );
        assert_eq!(
            json_in("2024-07-15T14:30:00Z", "Europe/London"),
            r#""2024-07-15T15:30:00+01:00""#
        );
    }

    #[test]
    fn the_default_zone_is_local_with_the_offset_of_each_date() {
        // The zone of the process, read and not set, thus parallel tests see
        // the same zone. A zone with no summer time gives one offset for both.
        let zone = clocktext::system_zone();
        for utc in ["2024-07-15T14:30:00Z", "2024-01-15T14:30:00Z"] {
            let ns = apple_ns_at(utc);
            assert_eq!(
                apple_timestamp_to_datetime(ns),
                apple_timestamp_in_zone(ns, &zone),
                "{utc}"
            );
        }
    }

    #[test]
    fn test_truncate_short_string() {
        assert_eq!(truncate_preview("hello", 10), "hello");
    }

    #[test]
    fn test_truncate_exact_length() {
        assert_eq!(truncate_preview("hello", 5), "hello");
    }

    #[test]
    fn test_truncate_long_string() {
        assert_eq!(
            truncate_preview("hello world this is long", 10),
            "hello w..."
        );
    }

    #[test]
    fn test_truncate_utf8_emoji() {
        assert_eq!(truncate_preview("🎉🎊🎁🎈🎂", 4), "🎉...");
    }

    #[test]
    fn test_truncate_utf8_japanese() {
        assert_eq!(truncate_preview("日本語テスト", 5), "日本...");
    }

    #[test]
    fn test_truncate_utf8_accented() {
        assert_eq!(truncate_preview("café au lait", 8), "café ...");
    }
}
