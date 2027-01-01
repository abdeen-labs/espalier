//! GitHub: signing in with a device code, the accounts signed in to, and
//! what the API says about a repository's pull requests and their checks.
//! Everything goes through a `Transport`, so tests run offline.

mod accounts;
mod api;
mod avatars;
mod branch_pull_requests;
mod checks;
mod cloneable;
mod create_pull_request;
mod create_repository;
mod endpoints;
mod http;
mod issues;
mod notifications;
mod oauth;
mod remotes;
mod rules;
mod users;

pub use accounts::{Account, AccountsStore, CredentialManager, MemorySecrets, SecretStore};
pub use api::{Api, FullRepository, Owner, Permissions, PullRequest, PullRequestRef, Repository};
pub use avatars::{load_avatar, Avatar, AvatarUser};
pub use branch_pull_requests::{
    backoff, BranchesAnswer, BranchesQuery, CheckState, HeadBranch, MergedPullRequest, OpenPullRequest, PullRequestState, Review,
};
pub use checks::{
    checks_summary, checks_title, duration_text, group_checks, is_failure, Check, CheckConclusion, CheckGroup, CheckStatus, CombinedChecks, Step, Tone,
    WorkflowRun,
};
pub use cloneable::{group_by_owner, resolve_clone, CloneInfo, Named, OwnerGroup};
pub use create_pull_request::{BypassReason, NewPullRequest};
pub use create_repository::NewRepository;
pub use endpoints::{
    application_settings_url, diff_fragment,
    enterprise_api_url, html_url, is_dot_com, is_dot_com_address, is_ghe, is_github_host, validate_address, AddressError, DOT_COM_API,
};
pub use http::{through_proxy, ApiError, HttpTransport, Method, Request, Response, Transport, TransportError};
pub use issues::{Issue, OpenIssues};
pub use notifications::{Notification, PullRequestEvent, Verdict, Watcher};
pub use oauth::{DeviceAuthorization, DeviceFlow, Endpoint, OAuthToken, Poll, Poller, SignInError};
pub use remotes::encode_component;
pub use rules::{branch_name_message, BranchRules, CommitWarning, Enforcement, Protection, RawRule, RuleFailures};
pub use users::{is_email_of, matching_people, preferred_email, private_email, Person};
