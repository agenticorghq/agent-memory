//! The error model (interfaces §5): one closed set of codes, one-line messages of at most 200
//! bytes, redacted, never echoing stored content; `field` is a path into the input.

use agent_memory_proto::v1::{Candidate, Error as WireError, ErrorCode};

use crate::storage::StoreError;

/// A business or dispatch error, as it travels in `XResponse.error`.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    pub hint: String,
    pub field: Option<String>,
    pub retry_after_ms: Option<u32>,
    pub candidates: Vec<Candidate>,
}

/// The longest message or hint (interfaces §5).
pub const MAX_MESSAGE: usize = 200;

fn clip(s: &str) -> String {
    let one_line: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let redacted = crate::redact::redact(&one_line).text;
    if redacted.len() <= MAX_MESSAGE {
        return redacted;
    }
    let mut end = MAX_MESSAGE - 3;
    while !redacted.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &redacted[..end])
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl AsRef<str>) -> Self {
        Self {
            code,
            message: clip(message.as_ref()),
            hint: String::new(),
            field: None,
            retry_after_ms: None,
            candidates: vec![],
        }
    }

    pub fn field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub fn hint(mut self, hint: impl AsRef<str>) -> Self {
        self.hint = clip(hint.as_ref());
        self
    }

    pub fn invalid(field: impl Into<String>, message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::InvalidInput, message).field(field)
    }

    pub fn not_found(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn forbidden(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::Forbidden, message)
    }

    pub fn conflict(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }

    pub fn too_large(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::TooLarge, message)
    }

    pub fn unsupported(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::Unsupported, message)
    }

    pub fn internal(message: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn busy(retry_after_ms: u32) -> Self {
        let mut e = Self::new(ErrorCode::Busy, "the agent's writer lane is full");
        e.retry_after_ms = Some(retry_after_ms);
        e
    }

    /// Busy for a reason other than a full writer lane (`message` says which).
    pub fn busy_because(message: impl AsRef<str>, retry_after_ms: u32) -> Self {
        let mut e = Self::new(ErrorCode::Busy, message);
        e.retry_after_ms = Some(retry_after_ms);
        e
    }

    /// The wire form.
    pub fn to_wire(&self) -> WireError {
        WireError {
            code: self.code as i32,
            message: self.message.clone(),
            hint: self.hint.clone(),
            field: self.field.clone(),
            retry_after_ms: self.retry_after_ms,
            candidates: self.candidates.clone(),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        use crate::storage::StoreErrorKind as K;
        match e.kind {
            K::NotFound => ApiError::not_found(e.message),
            K::Conflict => ApiError::conflict(e.message),
            K::Unsupported => ApiError::unsupported(e.message),
            K::Busy if e.message == crate::storage::READER_BUSY_MESSAGE => ApiError::busy_because(e.message, 100),
            K::Busy => ApiError::busy_because("the store is busy; retry", 100),
            K::Invalid => ApiError::invalid("agent_id", e.message),
            K::VersionUnsupported => ApiError::new(ErrorCode::Unavailable, "the store's schema is newer than this build"),
            // Storage failures are redacted and never echo content (§5): the message is generic.
            K::Io | K::Integrity => ApiError::new(ErrorCode::Storage, "storage failure"),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str_name(), self.message)
    }
}

impl std::error::Error for ApiError {}

/// The exit class of a code (interfaces §3.2): 0 ok, 1 refused or failed, 2 unusable command line.
pub fn exit_class(code: Option<ErrorCode>) -> agent_memory_proto::v1::ExitClass {
    use agent_memory_proto::v1::ExitClass;
    match code {
        None => ExitClass::Ok,
        Some(ErrorCode::AmbiguousAgent) => ExitClass::Usage,
        Some(_) => ExitClass::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_one_short_redacted_line() {
        let long = format!("bad\nvalue {}", "x".repeat(400));
        let e = ApiError::invalid("text", long);
        assert!(e.message.len() <= MAX_MESSAGE);
        assert!(!e.message.contains('\n'));
        let e = ApiError::invalid("text", "token=ghp_abcdefghijklmnopqrstuvwxyz0123456789");
        assert!(!e.message.contains("ghp_"), "{}", e.message);
    }

    #[test]
    fn a_reader_timeout_is_not_called_a_full_writer_lane() {
        use crate::storage::{StoreError, StoreErrorKind, READER_BUSY_MESSAGE};
        let e: ApiError = StoreError::new(StoreErrorKind::Busy, READER_BUSY_MESSAGE).into();
        assert_eq!(e.code, ErrorCode::Busy);
        assert_eq!(e.message, "no read connection free within 100 ms; retry");
        assert_eq!(e.retry_after_ms, Some(100));
        let e: ApiError = StoreError::new(StoreErrorKind::Busy, "commit: DatabaseBusy").into();
        assert!(!e.message.contains("writer lane"), "{}", e.message);
        assert!(ApiError::busy(1).message.contains("writer lane"));
    }
}
