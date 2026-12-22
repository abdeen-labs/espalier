//! AI features with the user's own providers (AIKit): the providers and
//! their keys, what may be sent to them, and writing commit messages.

mod commit_message;
mod errors;
mod http;
mod providers;
mod settings;
mod wire;

pub use commit_message::{generate_commit_message, repository_instructions, CommitMessage, Instructions, INSTRUCTIONS_PATHS};
pub use errors::{AiError, ErrorKind};
pub use http::{HttpTransport, RetryPolicy, Transport, TransportError, WireRequest, WireResponse};
pub use providers::{
    is_local_address, is_valid_address, make_model, make_provider, model_problem, provider_problem, requires_new_secret, AuthKind, Effort, Model, Provider,
    ProviderForm, ProviderKind, SecretChange, WireApi,
};
pub use settings::{AiSettings, Disclosure, Feature, Status};
pub use wire::{complete, Credential, ModelRequest, Prompt, Reply};
