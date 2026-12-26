//! Which server an address means, and its API's and pages' addresses.

pub const DOT_COM_API: &str = "https://api.github.com";

/// A URL's scheme, and its host with any port, in lower case.
fn parts(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic());
    (is_scheme && !host.is_empty() && !host.contains(char::is_whitespace)).then(|| (scheme.to_lowercase(), host.to_lowercase()))
}

pub(crate) fn hostname(url: &str) -> Option<String> {
    let (_, host) = parts(url)?;
    Some(host.split(':').next().unwrap_or_default().to_string())
}

pub fn is_dot_com(endpoint: &str) -> bool {
    matches!(hostname(endpoint).as_deref(), Some("api.github.com" | "github.com"))
}

/// Whether the endpoint is a GitHub Enterprise Cloud server with its own
/// domain (*.ghe.com).
pub fn is_ghe(endpoint: &str) -> bool {
    hostname(endpoint).is_some_and(|h| h.ends_with(".ghe.com"))
}

/// Whether a typed address means GitHub.com.
pub fn is_dot_com_address(address: &str) -> bool {
    let address = address.trim().to_lowercase();
    let host = address.strip_prefix("https://").unwrap_or(&address).split('/').next().unwrap_or_default();
    matches!(host, "github.com" | "api.github.com")
}

/// The server's API for the address of its pages.
pub fn enterprise_api_url(address: &str) -> String {
    let host = parts(address).map(|(_, host)| host).unwrap_or_default();
    if is_ghe(address) { format!("https://api.{host}") } else { format!("https://{host}/api/v3") }
}

/// Where the server's GraphQL API is.
pub(crate) fn graphql_url(endpoint: &str) -> String {
    let endpoint = endpoint.trim_end_matches('/');
    format!("{}/graphql", endpoint.strip_suffix("/v3").unwrap_or(endpoint))
}

/// The part of a commit's page that shows a file's diff.
pub fn diff_fragment(path: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(path.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    format!("diff-{hash}")
}

/// The account's page for Espalier in its GitHub settings, where an
/// organization's access is asked for.
pub fn application_settings_url(account: &crate::Account) -> String {
    let client = account.client_id.as_deref().unwrap_or(crate::oauth::DOT_COM_CLIENT_ID);
    format!("{}/settings/connections/applications/{client}", html_url(&account.endpoint))
}

/// The address of an endpoint's pages, with no slash at the end.
pub fn html_url(endpoint: &str) -> String {
    if is_dot_com(endpoint) {
        return "https://github.com".into();
    }
    let (scheme, host) = parts(endpoint).unwrap_or_default();
    let host = if is_ghe(endpoint) { host.strip_prefix("api.").unwrap_or(&host) } else { &host };
    format!("{scheme}://{host}")
}

/// Whether a remote's host is known to be GitHub without asking it.
pub fn is_github_host(host: &str) -> bool {
    let host = host.to_lowercase();
    host == "github.com" || host.ends_with(".ghe.com")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("That doesn't look like a valid address. Enter one like https://example.ghe.com.")]
    Invalid,
    #[error("Only https addresses are supported for GitHub Enterprise.")]
    NotHttps,
}

/// The address typed for an Enterprise server, with https when it has no
/// scheme.
pub fn validate_address(address: &str) -> Result<String, AddressError> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err(AddressError::Invalid);
    }
    let address = if trimmed.contains("://") { trimmed.to_string() } else { format!("https://{trimmed}") };
    match parts(&address) {
        None => Err(AddressError::Invalid),
        Some((scheme, _)) if scheme != "https" => Err(AddressError::NotHttps),
        Some(_) => Ok(address),
    }
}
