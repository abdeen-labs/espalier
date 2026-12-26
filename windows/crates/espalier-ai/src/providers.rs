//! The providers the user sets up, with their own keys (BYOK.swift,
//! BYOKProviderForm.swift).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    OpenAi,
    Azure,
    Anthropic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireApi {
    #[default]
    Completions,
    Responses,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    #[default]
    ApiKey,
    Bearer,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    XHigh,
}

impl Effort {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::XHigh];

    pub fn title(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "Extra high",
        }
    }

    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<Effort>,
}

/// A provider. Its key isn't here: that's in the Credential Manager.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ProviderKind,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_api: Option<WireApi>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azure_api_version: Option<String>,
    pub auth_kind: AuthKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_timeout_seconds: Option<f64>,
    pub models: Vec<Model>,
}

pub(crate) fn is_valid_timeout(seconds: f64) -> bool {
    seconds.is_finite() && seconds > 0.
}

fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Whether an address is a server on this computer.
pub fn is_local_address(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| is_loopback(&url))
}

/// Https anywhere, or http on this computer: a key never crosses a network
/// in the clear.
pub fn is_valid_address(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| match url.scheme() {
        "https" => url.host().is_some(),
        "http" => is_loopback(&url),
        _ => false,
    })
}

/// What's typed in the provider sheet. It has no `Debug`: it holds the key.
#[derive(Clone, Default)]
pub struct ProviderForm {
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub wire_api: WireApi,
    pub azure_api_version: String,
    pub auth_kind: AuthKind,
    pub secret: String,
    pub request_timeout_seconds: String,
    pub models: Vec<Model>,
}

/// What saving a provider does to its key. It has no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub enum SecretChange {
    Keep,
    Remove,
    Set(String),
}

/// Whether the key has to be typed: for a new provider, and when the kind of
/// key changes.
pub fn requires_new_secret(kind: AuthKind, existing: Option<&Provider>) -> bool {
    kind != AuthKind::None && existing.is_none_or(|p| p.auth_kind != kind)
}

/// What keeps a provider from being saved.
pub fn provider_problem(form: &ProviderForm, existing: Option<&Provider>) -> Option<String> {
    let fixed = |text: &str| Some(text.to_string());
    if form.name.trim().is_empty() {
        return fixed("Enter a name.");
    }
    if form.base_url.trim().is_empty() {
        return fixed("Enter a base URL.");
    }
    if !is_valid_address(form.base_url.trim()) {
        return fixed("Base URL must be an https URL, or an http URL pointing at the local machine.");
    }
    let ids: Vec<&str> = form.models.iter().map(|m| m.id.trim()).filter(|id| !id.is_empty()).collect();
    if ids.is_empty() {
        return fixed("Add at least one model.");
    }
    if let Some((_, id)) = ids.iter().enumerate().find(|(ix, id)| ids[..*ix].contains(id)) {
        return Some(format!("More than one model uses the identifier \u{201c}{id}\u{201d}."));
    }
    if form.secret.trim().is_empty() && requires_new_secret(form.auth_kind, existing) {
        return fixed(if form.auth_kind == AuthKind::Bearer { "Enter a bearer token." } else { "Enter an API key." });
    }
    let timeout = form.request_timeout_seconds.trim();
    if !timeout.is_empty() && !timeout.parse().is_ok_and(is_valid_timeout) {
        return fixed("Request timeout must be a positive number of seconds.");
    }
    None
}

/// The provider a valid form describes, and what to do with its key.
pub fn make_provider(form: &ProviderForm, existing: Option<&Provider>) -> (Provider, SecretChange) {
    let models = form.models.iter().filter(|m| !m.id.trim().is_empty()).map(|m| make_model(&m.id, &m.name, m.reasoning_effort)).collect();
    let version = form.azure_api_version.trim();
    let secret = form.secret.trim();
    let provider = Provider {
        id: existing.map_or_else(|| uuid::Uuid::new_v4().to_string(), |p| p.id.clone()),
        name: form.name.trim().into(),
        kind: form.kind,
        base_url: form.base_url.trim().into(),
        wire_api: (form.kind != ProviderKind::Anthropic).then_some(form.wire_api),
        azure_api_version: (form.kind == ProviderKind::Azure && !version.is_empty()).then(|| version.into()),
        auth_kind: form.auth_kind,
        request_timeout_seconds: form.request_timeout_seconds.trim().parse().ok(),
        models,
    };
    let change = if form.auth_kind == AuthKind::None {
        SecretChange::Remove
    } else if !secret.is_empty() {
        SecretChange::Set(secret.into())
    } else {
        SecretChange::Keep
    };
    (provider, change)
}

/// What keeps a model from being saved beside the provider's others.
pub fn model_problem(id: &str, others: &[&str]) -> Option<String> {
    let id = id.trim();
    if id.is_empty() {
        Some("Enter a model identifier.".into())
    } else if others.iter().any(|o| o.trim() == id) {
        Some(format!("Another model already uses the identifier \u{201c}{id}\u{201d}."))
    } else {
        None
    }
}

/// A model, named by its identifier when it has no name.
pub fn make_model(id: &str, name: &str, reasoning_effort: Option<Effort>) -> Model {
    let (id, name) = (id.trim(), name.trim());
    Model { id: id.into(), name: if name.is_empty() { id.into() } else { name.into() }, reasoning_effort }
}
