//! Requests and what the API answers.

use std::time::{Duration, SystemTime};

use serde::de::DeserializeOwned;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// A request. It has no `Debug`: its headers and body hold tokens.
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
    pub follows_redirects: bool,
}

#[derive(Clone, Default)]
pub struct Response {
    pub status: u16,
    /// The `Link` header, which names the next page.
    pub link: Option<String>,
    /// How long to wait before asking again, when the server says so or no
    /// requests are left.
    pub rate_limit_wait: Option<Duration>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Why no response came. Its text names no URL or header.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("The request timed out.")]
    TimedOut,
    #[error("Couldn't reach the server. Check your internet connection and try again.")]
    Unreachable,
    #[error("Espalier can't verify the identity of the server: its certificate is invalid or not trusted, which can mean someone is trying to intercept your data. If you trust this server, add its certificate to Windows' trusted root certificates and try again. If you're not sure, ask your system administrator.")]
    Untrusted,
}

pub trait Transport: Send + Sync {
    fn send(&self, request: Request) -> Result<Response, TransportError>;
}

/// Requests over the network, trusting the certificates Windows trusts.
pub struct HttpTransport {
    following: ureq::Agent,
    direct: ureq::Agent,
}

impl Default for HttpTransport {
    fn default() -> Self {
        let agent = |redirects: u32| {
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build();
            ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(redirects)
                .timeout_global(Some(Duration::from_secs(30)))
                .user_agent(format!("Espalier/{} (Windows)", env!("CARGO_PKG_VERSION")))
                .build()
                .new_agent()
        };
        Self { following: agent(10), direct: agent(0) }
    }
}

impl Transport for HttpTransport {
    fn send(&self, request: Request) -> Result<Response, TransportError> {
        let agent = if request.follows_redirects { &self.following } else { &self.direct };
        let method = match request.method {
            Method::Get => "GET",
            Method::Post => "POST",
        };
        let mut built = ureq::http::Request::builder().method(method).uri(&request.url);
        for (name, value) in &request.headers {
            built = built.header(*name, value);
        }
        let sent = match request.method {
            Method::Get => agent.run(through_proxy(agent, &request.url, built.body(()).map_err(|_| TransportError::Unreachable)?)),
            Method::Post => agent.run(through_proxy(agent, &request.url, built.body(request.body).map_err(|_| TransportError::Unreachable)?)),
        };
        let mut response = sent.map_err(failure)?;
        let link = response.headers().get("link").and_then(|v| v.to_str().ok()).map(str::to_string);
        let rate_limit_wait = rate_limit_wait(|name| response.headers().get(name)?.to_str().ok()?.trim().parse().ok(), SystemTime::now());
        let status = response.status().as_u16();
        let body = response.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(failure)?;
        Ok(Response { status, link, rate_limit_wait, body })
    }
}

/// `request` through the proxy Windows' settings name for its URL, if any.
pub fn through_proxy<B: ureq::AsSendBody>(agent: &ureq::Agent, url: &str, request: ureq::http::Request<B>) -> ureq::http::Request<B> {
    match espalier_proxy::proxy_for(url).and_then(|p| ureq::Proxy::new(&p).ok()) {
        Some(proxy) => agent.configure_request(request).proxy(Some(proxy)).build(),
        None => request,
    }
}

/// The wait the headers ask for: `retry-after`, or until the limit resets
/// once no requests are left.
fn rate_limit_wait(header: impl Fn(&str) -> Option<u64>, now: SystemTime) -> Option<Duration> {
    if let Some(seconds) = header("retry-after") {
        return Some(Duration::from_secs(seconds));
    }
    if header("x-ratelimit-remaining")? != 0 {
        return None;
    }
    let now = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Some(Duration::from_secs(header("x-ratelimit-reset").unwrap_or(now).saturating_sub(now)))
}

fn failure(error: ureq::Error) -> TransportError {
    match error {
        ureq::Error::Timeout(_) => TransportError::TimedOut,
        ureq::Error::Tls(_) | ureq::Error::NativeTls(_) => TransportError::Untrusted,
        _ => TransportError::Unreachable,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("{message}")]
    Status { status: u16, message: String },
    /// The wait it asked for, when it named one.
    #[error("GitHub's rate limit was reached. Try again later.")]
    RateLimited(Option<Duration>),
    #[error("GitHub's response couldn't be read.")]
    Unreadable,
}

#[derive(Deserialize)]
struct ErrorPayload {
    message: Option<String>,
    #[serde(default)]
    errors: Vec<serde_json::Value>,
}

/// The response's JSON, or the error GitHub describes in it.
pub(crate) fn parsed<T: DeserializeOwned>(response: &Response) -> Result<T, ApiError> {
    if response.ok() {
        return serde_json::from_slice(&response.body).map_err(|_| ApiError::Unreadable);
    }
    let payload: Option<ErrorPayload> = serde_json::from_slice(&response.body).ok();
    let mut message = payload.as_ref().and_then(|p| p.message.clone()).filter(|m| !m.is_empty());
    if let (Some(message), Some(payload)) = (&mut message, &payload) {
        let more: Vec<&str> =
            payload.errors.iter().filter_map(|e| e.as_str().or_else(|| e.get("message")?.as_str())).filter(|m| !m.is_empty()).collect();
        if !more.is_empty() {
            *message = format!("{message} ({})", more.join(", "));
        }
    }
    let message = message.unwrap_or_else(|| format!("GitHub answered with an error ({}).", response.status));
    Err(ApiError::Status { status: response.status, message })
}

/// The path of the next page, from the `Link` header. Only its path and
/// query are used, so the token never goes to another server.
pub(crate) fn next_page(link: Option<&str>) -> Option<String> {
    let next = link?.split(',').find(|part| part.contains("rel=\"next\""))?;
    let url = next.split_once('<')?.1.split_once('>')?.0;
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    Some(rest[rest.find('/')?..].to_string())
}

pub(crate) fn absolute(endpoint: &str, path: &str) -> String {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.strip_prefix("api/v3/").unwrap_or(path);
    format!("{}/{path}", endpoint.trim_end_matches('/'))
}
