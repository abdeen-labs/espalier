//! The providers saved on this computer, the model each feature uses, and
//! what the user agreed to send where (AIModel.swift, AIDataDisclosure.swift).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use espalier_github::SecretStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::providers::{is_local_address, is_valid_address, is_valid_timeout, AuthKind, Model, Provider, SecretChange};
use crate::wire::{Credential, ModelRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Feature {
    CommitMessageGeneration,
    ConflictResolution,
}

impl Feature {
    pub const ALL: [Self; 2] = [Self::CommitMessageGeneration, Self::ConflictResolution];

    fn id(self) -> &'static str {
        match self {
            Self::CommitMessageGeneration => "commit-message-generation",
            Self::ConflictResolution => "conflict-resolution",
        }
    }
}

/// What a feature sends, and to whom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub provider_name: String,
    pub host: String,
    pub summary: String,
    pub sent: Vec<&'static str>,
    pub advice: String,
    /// What agreeing is saved as: the feature, the provider, and its server,
    /// so another address asks again.
    pub consent: String,
}

impl Disclosure {
    pub fn of(feature: Feature, provider: &Provider) -> Self {
        let url = url::Url::parse(&provider.base_url).ok();
        let scheme = url.as_ref().map_or("", |u| u.scheme());
        let host = match url.as_ref().and_then(|u| Some((u.host_str()?, u.port()))) {
            Some((host, Some(port))) => format!("{host}:{port}"),
            Some((host, None)) => host.to_string(),
            None => provider.base_url.clone(),
        };
        let (purpose, sent, advice) = match feature {
            Feature::CommitMessageGeneration => (
                "To generate commit messages",
                vec![
                    "The diff of the changes being committed",
                    "The repository's commit message rules, when it has any",
                    "The repository's instructions for AI tools, when it has them",
                ],
                "Review and edit the generated message carefully before use.",
            ),
            Feature::ConflictResolution => (
                "To resolve conflicts",
                vec![
                    "The conflicting sections of each conflicted file, with a few lines of surrounding context",
                    "The paths of the conflicted files and the branch or commit on each side",
                    "Recent commit messages from both sides",
                    "The titles and descriptions of related pull requests",
                    "The repository's instructions for AI tools, when it has them",
                ],
                "Review the suggested resolutions carefully before applying them to your files.",
            ),
        };
        let name = &provider.name;
        let to = if is_local_address(&provider.base_url) { format!("{name}, a server on this computer ({host})") } else { format!("{name} at {host}") };
        Self {
            provider_name: name.clone(),
            summary: format!("{purpose}, Espalier sends the following to {to}:"),
            sent,
            advice: format!("This feature is powered by AI, so mistakes are possible. {advice}"),
            consent: format!("{}|{}|{scheme}://{host}", feature.id(), provider.id),
            host,
        }
    }
}

/// Where a feature stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NeedsProvider,
    NeedsModelChoice,
    NeedsConsent(Disclosure),
    Ready,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    providers: Vec<Value>,
    selections: BTreeMap<String, String>,
    consents: BTreeSet<String>,
}

pub struct AiSettings {
    file: Option<PathBuf>,
    secrets: Box<dyn SecretStore>,
    providers: Vec<Provider>,
    /// Saved providers this version can't read, kept as they are.
    unreadable: Vec<Value>,
    selections: BTreeMap<String, String>,
    consents: BTreeSet<String>,
}

fn secret_key(provider: &Provider) -> String {
    format!("AI provider - {}", provider.id)
}

/// What a model is saved as in a selection.
fn model_key(provider: &Provider, model: &Model) -> String {
    format!("byok:{}:{}", provider.id, model.id)
}

impl AiSettings {
    pub fn load(file: Option<PathBuf>, secrets: Box<dyn SecretStore>) -> Self {
        let saved: Saved = file.as_deref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut settings =
            Self { file, secrets, providers: Vec::new(), unreadable: Vec::new(), selections: saved.selections, consents: saved.consents };
        for value in saved.providers {
            match Provider::deserialize(&value) {
                Ok(p) if is_valid_address(&p.base_url) && p.request_timeout_seconds.is_none_or(is_valid_timeout) => settings.providers.push(p),
                _ => settings.unreadable.push(value),
            }
        }
        settings.drop_missing_selections();
        settings
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let mut providers: Vec<Value> = self.providers.iter().map(|p| serde_json::to_value(p).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
        providers.extend(self.unreadable.iter().cloned());
        let saved = Saved { providers, selections: self.selections.clone(), consents: self.consents.clone() };
        let json = serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        // Written beside and renamed over, so a crash can't leave half a file.
        let temporary = file.with_extension("json.tmp");
        std::fs::write(&temporary, json).and_then(|()| std::fs::rename(&temporary, file)).map_err(|e| e.to_string())
    }

    pub fn providers(&self) -> &[Provider] {
        &self.providers
    }

    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }

    /// Adds a provider, or replaces the one with its id, and does with its
    /// key what `secret` says. A changed address or feature asks again
    /// before anything is sent.
    pub fn put(&mut self, provider: Provider, secret: SecretChange) -> Result<(), String> {
        let key = secret_key(&provider);
        match secret {
            SecretChange::Keep => {}
            SecretChange::Remove => self.secrets.delete(&key).map_err(|e| {
                format!("Couldn't remove the credential for \"{}\" from Windows' Credential Manager. {e}", provider.name)
            })?,
            SecretChange::Set(value) => self.secrets.set(&key, &provider.name, &value).map_err(|e| {
                format!("Couldn't save the credential for \"{}\" in Windows' Credential Manager. {e}", provider.name)
            })?,
        }
        let name = provider.name.clone();
        let new: Vec<String> = Feature::ALL.map(|f| Disclosure::of(f, &provider).consent).to_vec();
        match self.providers.iter_mut().find(|p| p.id == provider.id) {
            Some(existing) => {
                let old = Feature::ALL.map(|f| Disclosure::of(f, existing).consent);
                *existing = provider;
                self.consents.retain(|c| new.contains(c) || !old.contains(c));
            }
            None => self.providers.push(provider),
        }
        self.drop_missing_selections();
        self.save().map_err(|e| format!("Couldn't save \"{name}\". {e}"))
    }

    /// Removes a provider with its key.
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let Some(provider) = self.provider(id).cloned() else { return Ok(()) };
        self.secrets.delete(&secret_key(&provider)).map_err(|e| {
            format!("Couldn't remove the credential for \"{}\" from Windows' Credential Manager. {e}", provider.name)
        })?;
        self.providers.retain(|p| p.id != id);
        self.drop_missing_selections();
        self.drop_consents(&provider);
        self.save()
    }

    fn drop_missing_selections(&mut self) {
        let keys: BTreeSet<String> = self.models().map(|(p, m)| model_key(p, m)).collect();
        self.selections.retain(|_, key| keys.contains(key));
    }

    // MARK: Models

    pub fn models(&self) -> impl Iterator<Item = (&Provider, &Model)> {
        self.providers.iter().flat_map(|p| p.models.iter().map(move |m| (p, m)))
    }

    /// The model a feature uses: the one chosen, or the only one there is.
    pub fn model(&self, feature: Feature) -> Option<(&Provider, &Model)> {
        if let Some(key) = self.selections.get(feature.id()) {
            if let Some(found) = self.models().find(|(p, m)| model_key(p, m) == *key) {
                return Some(found);
            }
        }
        let mut models = self.models();
        models.next().filter(|_| models.next().is_none())
    }

    /// Chooses the model at `index` of `models()`.
    pub fn choose_model(&mut self, feature: Feature, index: usize) -> Result<(), String> {
        let Some(key) = self.models().nth(index).map(|(p, m)| model_key(p, m)) else { return Ok(()) };
        self.selections.insert(feature.id().into(), key);
        self.save()
    }

    // MARK: Agreeing to send

    pub fn status(&self, feature: Feature) -> Status {
        if self.models().next().is_none() {
            return Status::NeedsProvider;
        }
        let Some((provider, _)) = self.model(feature) else { return Status::NeedsModelChoice };
        let disclosure = Disclosure::of(feature, provider);
        if self.consents.contains(&disclosure.consent) { Status::Ready } else { Status::NeedsConsent(disclosure) }
    }

    pub fn agree(&mut self, disclosure: &Disclosure) -> Result<(), String> {
        self.consents.insert(disclosure.consent.clone());
        self.save()
    }

    /// The features a provider may be sent changes for.
    pub fn agreed(&self, provider: &Provider) -> Vec<Feature> {
        Feature::ALL.into_iter().filter(|f| self.consents.contains(&Disclosure::of(*f, provider).consent)).collect()
    }

    pub fn revoke(&mut self, provider_id: &str) -> Result<(), String> {
        let Some(provider) = self.provider(provider_id).cloned() else { return Ok(()) };
        self.drop_consents(&provider);
        self.save()
    }

    fn drop_consents(&mut self, provider: &Provider) {
        let theirs = Feature::ALL.map(|f| Disclosure::of(f, provider).consent);
        self.consents.retain(|c| !theirs.contains(c));
    }

    /// The request a feature's model takes, with its key. None unless a
    /// model is chosen and the user agreed to send to it.
    pub fn request(&self, feature: Feature) -> Result<Option<ModelRequest>, String> {
        if self.status(feature) != Status::Ready {
            return Ok(None);
        }
        let Some((provider, model)) = self.model(feature) else { return Ok(None) };
        let credential = if provider.auth_kind == AuthKind::None {
            Credential::None
        } else {
            let is_bearer = provider.auth_kind == AuthKind::Bearer;
            let secret = self.secrets.get(&secret_key(provider)).map_err(|e| {
                format!("Could not read the credential for the AI provider '{}' from Windows' Credential Manager: {e}", provider.name)
            })?;
            match secret.filter(|s| !s.is_empty()) {
                Some(secret) if is_bearer => Credential::Bearer(secret),
                Some(secret) => Credential::ApiKey(secret),
                None => {
                    let noun = if is_bearer { "bearer token" } else { "API key" };
                    return Err(format!("No {noun} is saved for the AI provider \u{201c}{}\u{201d}. Enter it again in Settings ▸ AI.", provider.name));
                }
            }
        };
        Ok(Some(ModelRequest {
            model: model.id.clone(),
            kind: provider.kind,
            base_url: provider.base_url.clone(),
            wire_api: provider.wire_api.unwrap_or_default(),
            azure_api_version: provider.azure_api_version.clone(),
            credential,
            effort: model.reasoning_effort,
            timeout: Duration::from_secs_f64(provider.request_timeout_seconds.unwrap_or(if feature == Feature::ConflictResolution { 600. } else { 60. }).min(31_536_000.)),
        }))
    }
}
