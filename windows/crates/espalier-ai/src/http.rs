//! Requests to a provider: one deadline over every try, no redirects (they
//! could take the key elsewhere), and another try after a failure that may
//! pass (ProviderHTTPClient.swift).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::errors::{error_for_response, AiError, ErrorKind};

/// A request. It has no `Debug`: its headers hold the key.
pub struct WireRequest {
    pub url: url::Url,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct WireResponse {
    pub status: u16,
    /// With names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl WireResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.trim())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    TimedOut,
    Untrusted,
    Unreachable,
    Unreadable,
}

pub trait Transport: Send + Sync {
    fn send(&self, request: &WireRequest, timeout: Duration) -> Result<WireResponse, TransportError>;
}

/// The network, trusting the certificates Windows trusts.
pub struct HttpTransport {
    agent: ureq::Agent,
    /// For this computer's own servers, which no proxy is asked for.
    local: ureq::Agent,
}

impl Default for HttpTransport {
    fn default() -> Self {
        let config = || {
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build();
            ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .max_redirects_will_error(false)
                .user_agent(format!("Espalier/{} (Windows)", env!("CARGO_PKG_VERSION")))
        };
        Self { agent: config().build().new_agent(), local: config().proxy(None).build().new_agent() }
    }
}

const MAX_BODY: u64 = 64 * 1024 * 1024;

impl Transport for HttpTransport {
    fn send(&self, request: &WireRequest, timeout: Duration) -> Result<WireResponse, TransportError> {
        let agent = if crate::is_local_address(request.url.as_str()) { &self.local } else { &self.agent };
        let mut built = ureq::http::Request::post(request.url.as_str());
        for (name, value) in &request.headers {
            built = built.header(*name, value);
        }
        let built = built.body(request.body.as_slice()).map_err(|_| TransportError::Unreachable)?;
        let is_local = crate::is_local_address(request.url.as_str());
        let built = if is_local { built } else { espalier_github::through_proxy(agent, request.url.as_str(), built) };
        let built = agent.configure_request(built).timeout_global(Some(timeout)).build();
        let mut response = agent.run(built).map_err(failure)?;
        let headers = response.headers().iter().filter_map(|(n, v)| Some((n.as_str().to_string(), v.to_str().ok()?.to_string()))).collect();
        let status = response.status().as_u16();
        let body = response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(failure)?;
        Ok(WireResponse { status, headers, body })
    }
}

fn failure(error: ureq::Error) -> TransportError {
    match error {
        ureq::Error::Timeout(_) => TransportError::TimedOut,
        ureq::Error::Tls(_) | ureq::Error::NativeTls(_) => TransportError::Untrusted,
        ureq::Error::Protocol(_) | ureq::Error::BodyExceedsLimit(_) => TransportError::Unreadable,
        _ => TransportError::Unreachable,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub retries: u32,
    pub first_delay: Duration,
    pub longest_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { retries: 2, first_delay: Duration::from_millis(500), longest_delay: Duration::from_secs(8) }
    }
}

impl RetryPolicy {
    /// Twice as long each time, up to a quarter shorter by chance so many
    /// clients don't come back at once.
    fn backoff(&self, retry: u32) -> Duration {
        let delay = self.first_delay.saturating_mul(1 << retry.min(16)).min(self.longest_delay);
        let mut byte = [0u8];
        let _ = getrandom::fill(&mut byte);
        delay.mul_f64(1. - f64::from(byte[0]) / 255. * 0.25)
    }

    /// How long to wait after a response, or None when trying again won't
    /// help.
    fn after(&self, response: &WireResponse, retry: u32) -> Option<Duration> {
        let may_pass = match response.header("x-should-retry") {
            Some("true") => true,
            Some("false") => false,
            _ => matches!(response.status, 408 | 409 | 429 | 500..),
        };
        may_pass.then(|| asked_delay(response).unwrap_or_else(|| self.backoff(retry)))
    }
}

/// The wait the server asks for, when it's under a minute.
fn asked_delay(response: &WireResponse) -> Option<Duration> {
    let number = |name: &str| response.header(name).and_then(|v| v.parse::<f64>().ok());
    let milliseconds = number("retry-after-ms").or_else(|| number("retry-after").map(|s| s * 1000.)).or_else(|| {
        let date = jiff::fmt::rfc2822::DateTimeParser::new().parse_timestamp(response.header("retry-after")?).ok()?;
        Some((date.as_millisecond() - jiff::Timestamp::now().as_millisecond()) as f64)
    })?;
    (0. ..60_000.).contains(&milliseconds).then(|| Duration::from_secs_f64(milliseconds / 1000.))
}

/// The time a request has, over all its tries.
pub(crate) struct Deadline {
    timeout: Duration,
    end: Instant,
}

impl Deadline {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout, end: Instant::now() + timeout }
    }

    fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    fn passed(&self) -> AiError {
        let seconds = (self.timeout.as_secs_f64() * 10.).round() / 10.;
        let unit = if seconds == 1. { "second" } else { "seconds" };
        AiError::new(ErrorKind::TimedOut, format!("The model didn't respond within {seconds} {unit}."))
    }
}

/// Waits, but not past being cancelled.
fn wait(delay: Duration, cancelled: &AtomicBool) {
    let end = Instant::now() + delay;
    while !cancelled.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

/// The body of a successful answer.
pub(crate) fn send(transport: &dyn Transport, policy: RetryPolicy, request: &WireRequest, deadline: &Deadline, cancelled: &AtomicBool) -> Result<Vec<u8>, AiError> {
    let mut retry = 0;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(ErrorKind::Cancelled.into());
        }
        let left = deadline.left();
        if left.is_zero() {
            return Err(deadline.passed());
        }
        let (error, delay) = match transport.send(request, left) {
            Ok(response) if (200..300).contains(&response.status) => return Ok(response.body),
            Ok(response) if (300..400).contains(&response.status) => {
                let to = response.header("location").map(|l| format!(" to {l}")).unwrap_or_default();
                let message = format!("The provider redirected the request{to}. Check the base URL in the provider's settings.");
                (AiError::new(ErrorKind::InvalidResponse, message), None)
            }
            Ok(response) => {
                let error = error_for_response(response.status, &String::from_utf8_lossy(&response.body));
                let delay = if error.kind == ErrorKind::RequestTooLarge { None } else { policy.after(&response, retry) };
                (error, delay)
            }
            Err(TransportError::TimedOut) => (deadline.passed(), None),
            Err(TransportError::Unreadable) => (ErrorKind::InvalidResponse.into(), None),
            Err(TransportError::Untrusted) => {
                (AiError::new(ErrorKind::Network, "Espalier can't verify the identity of the provider's server: its certificate is invalid or not trusted."), None)
            }
            Err(TransportError::Unreachable) => (ErrorKind::Network.into(), Some(policy.backoff(retry))),
        };
        match delay {
            Some(delay) if retry < policy.retries && delay < deadline.left() => wait(delay, cancelled),
            _ => return Err(error),
        }
        retry += 1;
    }
}
