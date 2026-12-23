//! Signing in with a code the user enters in the browser (OAuth's device
//! flow, RFC 8628), which needs no client secret.

use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::accounts::Account;
use crate::api::Api;
use crate::endpoints::{enterprise_api_url, html_url, is_dot_com_address, validate_address, AddressError, DOT_COM_API};
use crate::http::{absolute, Method, Request, Transport, TransportError};
use crate::remotes::encode_component;

pub(crate) const DOT_COM_CLIENT_ID: &str = "Ov23liPybuNotM82b8a0";
const SCOPES: &str = "repo user workflow";
const DEFAULT_INTERVAL: u64 = 5;
const SLOW_DOWN_INCREMENT: u64 = 5;
/// The longest lifetime or interval taken from a server: ten years.
const LONGEST: u64 = 10 * 365 * 24 * 60 * 60;

/// The server to sign in to, and the OAuth app to sign in with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub api: String,
    pub client_id: String,
}

impl Endpoint {
    pub fn dot_com() -> Self {
        Self { api: DOT_COM_API.into(), client_id: DOT_COM_CLIENT_ID.into() }
    }

    pub fn enterprise(address: &str, client_id: &str) -> Result<Self, SignInError> {
        if is_dot_com_address(address) {
            return Ok(Self::dot_com());
        }
        let address = validate_address(address)?;
        let client_id = client_id.trim();
        if client_id.is_empty() {
            return Err(SignInError::MissingClientId);
        }
        Ok(Self { api: enterprise_api_url(&address), client_id: client_id.into() })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    #[error("The sign-in code has expired. Try signing in again.")]
    ExpiredToken,
    #[error("The authorization request was denied. Try signing in again.")]
    AccessDenied,
    #[error("This server doesn't support signing in with a device code.")]
    UnsupportedGrantType,
    #[error("The OAuth app client ID isn't valid on this server. Check the client ID and try again.")]
    IncorrectClientCredentials,
    #[error("The sign-in code isn't valid. Try signing in again.")]
    IncorrectDeviceCode,
    #[error("Device flow isn't enabled for this OAuth app. Enable it in the app's settings on the server and try again.")]
    DeviceFlowDisabled,
    #[error("Your account needs a verified primary email address. Verify it in your email settings on GitHub, then try signing in again.")]
    UnverifiedEmail,
    #[error("Enter the client ID of an OAuth app registered on this server.")]
    MissingClientId,
    #[error("The device authorization response is invalid.")]
    InvalidResponse,
    #[error("The OAuth token response is invalid.")]
    InvalidToken,
    #[error("The OAuth token request failed.")]
    Failed,
    #[error("The OAuth token request timed out.")]
    TimedOut,
    #[error(transparent)]
    Address(#[from] AddressError),
    #[error(transparent)]
    Untrusted(TransportError),
}

impl SignInError {
    fn named(code: &str) -> Self {
        match code {
            "expired_token" => Self::ExpiredToken,
            "access_denied" => Self::AccessDenied,
            "unsupported_grant_type" => Self::UnsupportedGrantType,
            "incorrect_client_credentials" => Self::IncorrectClientCredentials,
            "incorrect_device_code" => Self::IncorrectDeviceCode,
            "device_flow_disabled" => Self::DeviceFlowDisabled,
            "unverified_user_email" => Self::UnverifiedEmail,
            _ => Self::Failed,
        }
    }
}

impl From<TransportError> for SignInError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::TimedOut => Self::TimedOut,
            TransportError::Unreachable => Self::Failed,
            TransportError::Untrusted => Self::Untrusted(error),
        }
    }
}

/// The code to enter, and where. It has no `Debug`: the device code can be
/// exchanged for a token.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceAuthorization {
    device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_at: SystemTime,
    interval: u64,
}

/// A token and when it stops working. It has no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthToken {
    pub access_token: String,
    pub expires_at: Option<SystemTime>,
}

pub enum Poll {
    Token(OAuthToken),
    Pending,
    SlowDown(Option<u64>),
}

/// How long to wait before asking again whether the user has authorized.
pub struct Poller {
    interval: u64,
    expires_at: SystemTime,
}

impl Poller {
    pub fn new(authorization: &DeviceAuthorization) -> Self {
        let interval = if authorization.interval > 0 { authorization.interval } else { DEFAULT_INTERVAL };
        Self { interval, expires_at: authorization.expires_at }
    }

    pub fn wait(&self) -> Duration {
        Duration::from_secs(self.interval)
    }

    pub fn is_expired(&self, now: SystemTime) -> bool {
        now >= self.expires_at
    }

    /// Asks less often, as the server wants.
    pub fn slow_down(&mut self, server: Option<u64>) {
        self.interval = (self.interval + SLOW_DOWN_INCREMENT).max(server.unwrap_or(0)).min(LONGEST);
    }
}

pub struct DeviceFlow<'a> {
    pub endpoint: Endpoint,
    pub transport: &'a dyn Transport,
}

impl DeviceFlow<'_> {
    pub fn request_code(&self, now: SystemTime) -> Result<DeviceAuthorization, SignInError> {
        let body = self.post("login/device/code", &[("client_id", &self.endpoint.client_id), ("scope", SCOPES)], SignInError::InvalidResponse)?;
        if let Some(error) = body.get("error") {
            return Err(error.as_str().map_or(SignInError::Failed, SignInError::named));
        }
        let text = |key: &str| body.get(key).and_then(Value::as_str).filter(|v| is_token(v)).map(str::to_string);
        let verification_url = text("verification_uri").filter(|url| is_web_page(url));
        let lifetime = body.get("expires_in").and_then(Value::as_u64).filter(|s| (1..=LONGEST).contains(s));
        let interval = match body.get("interval") {
            None => Some(DEFAULT_INTERVAL),
            Some(value) => value.as_u64().filter(|s| *s <= LONGEST),
        };
        match (text("device_code"), text("user_code"), verification_url, lifetime, interval) {
            (Some(device_code), Some(user_code), Some(verification_url), Some(lifetime), Some(interval)) => Ok(DeviceAuthorization {
                device_code,
                user_code,
                verification_url,
                expires_at: now + Duration::from_secs(lifetime),
                interval,
            }),
            _ => Err(SignInError::InvalidResponse),
        }
    }

    /// Asks once whether the user has authorized Espalier.
    pub fn poll(&self, authorization: &DeviceAuthorization, now: SystemTime) -> Result<Poll, SignInError> {
        let parameters = [
            ("client_id", self.endpoint.client_id.as_str()),
            ("device_code", &authorization.device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ];
        let body = self.post("login/oauth/access_token", &parameters, SignInError::InvalidToken)?;
        match body.get("error").map(Value::as_str) {
            None => parse_token(&body, now).map(Poll::Token),
            Some(Some("authorization_pending")) => Ok(Poll::Pending),
            Some(Some("slow_down")) => Ok(Poll::SlowDown(body.get("interval").and_then(Value::as_u64).filter(|s| *s > 0))),
            Some(code) => Err(code.map_or(SignInError::Failed, SignInError::named)),
        }
    }

    /// The account a token is for.
    pub fn account(&self, token: OAuthToken) -> Result<Account, crate::http::ApiError> {
        let mut account = Api { endpoint: &self.endpoint.api, token: &token.access_token, transport: self.transport }.account(&[])?;
        account.token_expires_at = token.expires_at.and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs());
        account.client_id = Some(self.endpoint.client_id.clone());
        Ok(account)
    }

    fn post(&self, path: &str, parameters: &[(&str, &str)], unreadable: SignInError) -> Result<Value, SignInError> {
        let body = parameters.iter().map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v))).collect::<Vec<_>>().join("&");
        let response = self.transport.send(Request {
            method: Method::Post,
            url: absolute(&html_url(&self.endpoint.api), path),
            headers: vec![("Accept", "application/json".into()), ("Content-Type", "application/x-www-form-urlencoded".into())],
            body: body.into_bytes(),
            // The body holds the device code: it goes nowhere else.
            follows_redirects: false,
        })?;
        let value: Option<Value> = serde_json::from_slice(&response.body).ok();
        match value {
            // GitHub describes some errors with a 4xx status.
            Some(value) if response.status < 500 && (response.ok() || value.get("error").is_some()) => Ok(value),
            None if response.ok() => Err(unreadable),
            _ => Err(SignInError::Failed),
        }
    }
}

fn is_token(value: &str) -> bool {
    !value.is_empty() && !value.contains(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

fn is_web_page(url: &str) -> bool {
    url.starts_with("https://") && !url.contains(|c: char| c.is_control() || c == '"')
}

fn parse_token(body: &Value, now: SystemTime) -> Result<OAuthToken, SignInError> {
    let token = body.get("access_token").and_then(Value::as_str).filter(|t| is_token(t)).ok_or(SignInError::InvalidToken)?;
    let is_bearer = body.get("token_type").is_none_or(|t| t.as_str().is_some_and(|t| t.eq_ignore_ascii_case("bearer")));
    let expires_at = match body.get("expires_in") {
        None => None,
        Some(seconds) => Some(now + Duration::from_secs(seconds.as_u64().filter(|s| *s <= LONGEST).ok_or(SignInError::InvalidToken)?)),
    };
    if !is_bearer {
        return Err(SignInError::InvalidToken);
    }
    Ok(OAuthToken { access_token: token.into(), expires_at })
}
