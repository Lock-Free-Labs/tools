//! The data of one indexed session.

use std::path::PathBuf;

use claude_transcript::{CompactionFacts, SessionId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize, Serializer};

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// The person.
    User,
    /// The model.
    Assistant,
}

/// The place of one message inside `Session::text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSpan {
    /// Who wrote the message.
    pub role: Role,
    /// The byte offset of the first byte of the message.
    pub start: usize,
    /// The byte offset after the last byte of the message.
    pub end: usize,
}

/// One compaction of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionPoint {
    /// The count of messages kept before the compact boundary.
    pub before_message: usize,
    /// The token count before the compaction, when the line states it.
    pub pre_tokens: Option<u64>,
}

/// Write `time` into the index as RFC 3339 in UTC, with 0, 3, 6, or 9 digits of the
/// second. Each version of chf wrote this text. `Timestamp` writes only the digits
/// that it needs, for example `.5` in place of `.500`.
fn write_index_time<S: Serializer>(time: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    let digits = match time.subsec_nanosecond() {
        0 => 0,
        nanos if nanos % 1_000_000 == 0 => 3,
        nanos if nanos % 1_000 == 0 => 6,
        _ => 9,
    };
    serializer.collect_str(&format_args!("{time:.digits$}"))
}

/// Everything chf keeps about one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The id of the session.
    pub id: SessionId,
    /// The path of the transcript file.
    pub path: PathBuf,
    /// The first non-empty working directory of the transcript.
    pub cwd: Option<String>,
    /// The last non-empty git branch of the transcript.
    pub git_branch: Option<String>,
    /// The title from the last `ai-title` record.
    pub ai_title: Option<String>,
    /// The time of the last conversation record, else the file mtime.
    #[serde(serialize_with = "write_index_time")]
    pub last_activity: Timestamp,
    /// What the transcript says about its compactions.
    pub compaction: CompactionFacts,
    /// The text of each message, joined with `'\0'`.
    pub text: String,
    /// The place of each message in `text`.
    pub messages: Vec<MessageSpan>,
    /// One entry for each compact boundary line, in file order.
    pub compaction_points: Vec<CompactionPoint>,
    /// The label of the backup that holds the transcript. `None` for a
    /// transcript of this account. It is a fact of the store and not of the
    /// transcript, thus the cache does not hold it.
    #[serde(skip)]
    pub backup: Option<String>,
}

impl Session {
    /// The text of the message at `index`. A bad index gives an empty string.
    ///
    /// The spans sit on char boundaries by construction, so `get` does not fail
    /// for a `Session` that `extract` made.
    #[must_use]
    pub fn message_text(&self, index: usize) -> &str {
        self.messages
            .get(index)
            .and_then(|span| self.text.get(span.start..span.end))
            .unwrap_or("")
    }

    /// `ai_title`, else the first non-empty line of the first user message, else `None`.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        if let Some(title) = self.ai_title.as_deref() {
            return Some(title);
        }
        let index = self.messages.iter().position(|span| {
            span.role == Role::User && !self.message_text_of(span).trim().is_empty()
        })?;
        self.message_text(index)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
    }

    /// `before_message` of the last compaction point.
    #[must_use]
    pub fn last_compaction_before(&self) -> Option<usize> {
        self.compaction_points
            .last()
            .map(|point| point.before_message)
    }

    fn message_text_of(&self, span: &MessageSpan) -> &str {
        self.text.get(span.start..span.end).unwrap_or("")
    }
}
