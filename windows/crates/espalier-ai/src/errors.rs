//! What can go wrong with a provider, in words for the user (AIError.swift).

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Authentication,
    PermissionDenied,
    NotFound,
    Billing,
    QuotaExceeded,
    RateLimited,
    RequestTooLarge,
    BadRequest,
    Server,
    TimedOut,
    Network,
    InvalidResponse,
    Refused,
    OutputLimitReached,
    InvalidConfiguration,
    Cancelled,
}

impl ErrorKind {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Authentication => "The provider didn't accept the API key or token. Check the credentials in the provider's settings.",
            Self::PermissionDenied => "The provider denied access to this model.",
            Self::NotFound => "The provider couldn't find the model or endpoint. Check the base URL and model ID in the provider's settings.",
            Self::Billing => "The provider returned a billing error.",
            Self::QuotaExceeded => "You have reached your usage limit with this provider.",
            Self::RateLimited => "The provider is receiving too many requests.",
            Self::RequestTooLarge => "The request is too large for this model.",
            Self::BadRequest => "The provider rejected the request.",
            Self::Server => "The provider had a problem handling the request. Try again later.",
            Self::TimedOut => "The model didn't respond in time.",
            Self::Network => "Could not connect to the provider.",
            Self::InvalidResponse => "The provider sent a response that couldn't be read.",
            Self::Refused => "The model declined to respond.",
            Self::OutputLimitReached => "The model's response was cut off at its output limit.",
            Self::InvalidConfiguration => "Base URL must be an https URL, or an http URL pointing at the local machine.",
            Self::Cancelled => "Commit message generation was cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct AiError {
    pub kind: ErrorKind,
    pub message: String,
}

impl AiError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    /// Whether every other request would fail the same way.
    pub(crate) fn affects_all_requests(&self) -> bool {
        use ErrorKind::*;
        matches!(self.kind, Authentication | PermissionDenied | NotFound | Billing | QuotaExceeded | RateLimited | Network | InvalidConfiguration)
    }

    /// Whether the provider's settings are at fault.
    pub fn is_fixed_in_settings(&self) -> bool {
        matches!(self.kind, ErrorKind::Authentication | ErrorKind::PermissionDenied | ErrorKind::NotFound | ErrorKind::InvalidConfiguration)
    }
}

impl From<ErrorKind> for AiError {
    fn from(kind: ErrorKind) -> Self {
        Self::new(kind, kind.message())
    }
}

pub(crate) fn non_blank(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// The error in a response that isn't a success.
pub(crate) fn error_for_response(status: u16, body: &str) -> AiError {
    let body = body.trim();
    let mut message = body.to_string();
    let mut code = None;
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        message = non_blank(Some(&parsed)).unwrap_or_default().to_string();
        // Some send the error in a list.
        let object = parsed.as_array().and_then(|a| a.first()).unwrap_or(&parsed);
        let error = object.get("error");
        let found = error.and_then(|e| non_blank(e.get("message"))).or_else(|| non_blank(error)).or_else(|| non_blank(object.get("message")));
        if let Some(found) = found {
            message = found.to_string();
        }
        code = error.and_then(|e| non_blank(e.get("code")).or_else(|| non_blank(e.get("type")))).map(str::to_string);
    } else if body.starts_with('<') {
        // A proxy's page.
        message.clear();
    }
    let kind = kind_for_status(status, code.as_deref(), &message);
    if message.is_empty() { kind.into() } else { AiError::new(kind, message) }
}

fn kind_for_status(status: u16, code: Option<&str>, message: &str) -> ErrorKind {
    let lower = message.to_lowercase();
    match status {
        401 => ErrorKind::Authentication,
        402 => ErrorKind::Billing,
        403 => ErrorKind::PermissionDenied,
        404 => ErrorKind::NotFound,
        408 => ErrorKind::TimedOut,
        413 => ErrorKind::RequestTooLarge,
        429 if code == Some("insufficient_quota") => ErrorKind::QuotaExceeded,
        429 if lower.contains("request too large") => ErrorKind::RequestTooLarge,
        429 => ErrorKind::RateLimited,
        400..=499 => {
            let too_long = ["prompt is too long", "maximum context length", "exceed context limit"];
            if code == Some("context_length_exceeded") || too_long.iter().any(|t| lower.contains(t)) {
                ErrorKind::RequestTooLarge
            } else {
                ErrorKind::BadRequest
            }
        }
        500.. => ErrorKind::Server,
        _ => ErrorKind::InvalidResponse,
    }
}

/// An error a provider reports inside a success.
pub(crate) fn reported_error(error: &Value) -> AiError {
    let code = non_blank(error.get("code")).or_else(|| non_blank(error.get("type")));
    let kind = match code {
        Some("authentication_error" | "invalid_api_key") => ErrorKind::Authentication,
        Some("permission_error") => ErrorKind::PermissionDenied,
        Some("not_found_error") => ErrorKind::NotFound,
        Some("billing_error") => ErrorKind::Billing,
        Some("insufficient_quota") => ErrorKind::QuotaExceeded,
        Some("rate_limit_error" | "rate_limit_exceeded") => ErrorKind::RateLimited,
        Some("request_too_large" | "context_length_exceeded") => ErrorKind::RequestTooLarge,
        Some("invalid_request_error" | "invalid_prompt") => ErrorKind::BadRequest,
        _ => ErrorKind::Server,
    };
    match non_blank(error.get("message")).or_else(|| non_blank(Some(error))) {
        Some(message) => AiError::new(kind, message),
        None => kind.into(),
    }
}
