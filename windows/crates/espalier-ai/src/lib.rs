//! AI features with the user's own providers (AIKit): the providers and
//! their keys, what may be sent to them, and writing commit messages and
//! resolving conflicts.

mod assisted_commit;
mod commit_message;
mod conflict_chunks;
mod conflict_context;
mod conflict_resolution;
mod errors;
mod http;
mod providers;
mod settings;
mod wire;

pub use assisted_commit::{plan_commits, ChangeUnit, CommitGroup, PlanAnswer, PlanningMode};
pub use commit_message::{generate_commit_message, repository_instructions, CommitMessage, Instructions, INSTRUCTIONS_PATHS};
pub use conflict_context::{pull_request_numbers, ConflictCommit, ConflictContents, ConflictContext, ConflictFile, ConflictPullRequest, ConflictSide, MAX_FILE_SIZE};
pub use conflict_resolution::{resolve_conflicts, ConflictOutcome, FileResolution, Reference, Resolution, Summary};
pub use errors::{AiError, ErrorKind};
pub use http::{HttpTransport, RetryPolicy, Transport, TransportError, WireRequest, WireResponse};
pub use providers::{
    is_local_address, is_valid_address, make_model, make_provider, model_problem, provider_problem, requires_new_secret, AuthKind, Effort, Model, Provider,
    ProviderForm, ProviderKind, SecretChange, WireApi,
};
pub use settings::{AiSettings, Disclosure, Feature, Status};
pub use wire::{complete, Credential, ModelRequest, Prompt, Reply};
