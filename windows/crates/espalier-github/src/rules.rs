//! What GitHub allows on a branch: whether the account can push to it, and
//! the repository's rules for its commits and name (BranchRules.swift).

use std::collections::HashMap;

use regex::Regex;
use serde::Deserialize;

use crate::api::Api;
use crate::endpoints::{is_dot_com, is_ghe};
use crate::http::ApiError;
use crate::remotes::encode_component;

const PUSH_CONTROL_ACCEPT: &str = "application/vnd.github.phandalin-preview";

#[derive(Deserialize)]
struct PushControl {
    #[serde(default)]
    required_status_checks: Vec<String>,
    #[serde(default)]
    required_approving_review_count: u32,
    allow_actor: bool,
}

/// How strictly a rule applies to the account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Enforcement {
    #[default]
    None,
    /// The account can push anyway.
    Bypass,
    Enforced,
}

impl Enforcement {
    fn raise(&mut self, to: Self) {
        *self = (*self).max(to);
    }
}

/// A rule in GitHub's words for a branch.
#[derive(Clone, Debug, Deserialize)]
pub struct RawRule {
    #[serde(rename = "type")]
    pub kind: String,
    pub ruleset_id: u64,
    /// Each kind has its own.
    #[serde(default)]
    pub parameters: serde_json::Value,
}

#[derive(Deserialize)]
struct Pattern {
    #[serde(default)]
    negate: Option<bool>,
    pattern: String,
    operator: String,
}

/// A rule about the text of a message, an email address or a name.
#[derive(Clone, Debug)]
pub struct TextRule {
    pub description: String,
    pub ruleset: u64,
    enforcement: Enforcement,
    /// None when the pattern can't be read: everything passes.
    regex: Option<Regex>,
    negate: bool,
}

impl TextRule {
    fn new(raw: &RawRule, enforcement: Enforcement) -> Option<Self> {
        let p: Pattern = serde_json::from_value(raw.parameters.clone()).ok()?;
        let negate = p.negate.unwrap_or(false);
        let quoted = regex::escape(&p.pattern);
        let (verb, pattern) = match p.operator.as_str() {
            "starts_with" => ("start with ", Some(format!("^{quoted}"))),
            "ends_with" => ("end with ", Some(format!("{quoted}$"))),
            "contains" => ("contain ", Some(quoted)),
            "regex" => ("match the regular expression ", Some(from_re2(&p.pattern))),
            _ => ("", None),
        };
        Some(Self {
            description: format!("must {}{verb}\"{}\"", if negate { "not " } else { "" }, p.pattern),
            ruleset: raw.ruleset_id,
            enforcement,
            regex: pattern.and_then(|p| Regex::new(&p).ok()),
            negate,
        })
    }

    fn passes(&self, text: &str) -> bool {
        self.regex.as_ref().is_none_or(|r| r.is_match(text) != self.negate)
    }
}

/// RE2's syntax as the regex crate reads it: `\d`, `\w`, `\s` and `\b` are
/// ASCII, `\Q…\E` quotes, and a class has no set operators.
fn from_re2(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let (mut at, mut in_class, mut class_start) = (0, false, 0);
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        if c == '\\' {
            match next {
                Some('Q') => {
                    let rest: String = chars[at + 2..].iter().collect();
                    let quoted = rest.split("\\E").next().unwrap_or_default();
                    out.push_str(&regex::escape(quoted));
                    at += 2 + quoted.chars().count() + 2;
                    continue;
                }
                Some('d') => out.push_str("[0-9]"),
                Some('D') => out.push_str("[^0-9]"),
                Some('s') => out.push_str(r"[\t\n\f\r ]"),
                Some('S') => out.push_str(r"[^\t\n\f\r ]"),
                Some('w') => out.push_str("[0-9A-Za-z_]"),
                Some('W') => out.push_str("[^0-9A-Za-z_]"),
                Some('b') if !in_class => out.push_str(r"(?-u:\b)"),
                Some(n) => out.extend([c, n]),
                None => out.push(c),
            }
            at += 2;
            continue;
        }
        if !in_class {
            out.push(c);
            at += 1;
            if c == '[' {
                in_class = true;
                if next == Some('^') {
                    out.push('^');
                    at += 1;
                }
                class_start = at;
            }
            continue;
        }
        if c == '[' && next == Some(':') {
            let rest: String = chars[at..].iter().collect();
            if let Some(end) = rest.find(":]") {
                out.push_str(&rest[..end + 2]);
                at += rest[..end + 2].chars().count();
                continue;
            }
        }
        match c {
            // First in its class, a bracket is one of its characters.
            ']' if at == class_start => out.push_str(r"\]"),
            ']' => {
                in_class = false;
                out.push(c);
            }
            '[' | '&' | '~' => out.extend(['\\', c]),
            _ => out.push(c),
        }
        at += 1;
    }
    out
}

/// The rules a text breaks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleFailures {
    /// What each asks for, and its ruleset.
    pub failed: Vec<(String, u64)>,
    pub bypassed: Vec<(String, u64)>,
}

impl RuleFailures {
    fn of(rules: &[TextRule], text: &str) -> Self {
        let mut failures = Self::default();
        for rule in rules.iter().filter(|r| !r.passes(text)) {
            let list = if rule.enforcement == Enforcement::Enforced { &mut failures.failed } else { &mut failures.bypassed };
            list.push((rule.description.clone(), rule.ruleset));
        }
        failures
    }

    pub fn enforcement(&self) -> Enforcement {
        match (self.failed.is_empty(), self.bypassed.is_empty()) {
            (false, _) => Enforcement::Enforced,
            (true, false) => Enforcement::Bypass,
            (true, true) => Enforcement::None,
        }
    }

    pub fn count(&self) -> usize {
        self.failed.len() + self.bypassed.len()
    }

    /// "This commit message fails 2 rules, but you can bypass them."
    pub fn summary(&self, subject: &str) -> Option<String> {
        let (count, enforcement) = (self.count(), self.enforcement());
        let end = match enforcement {
            Enforcement::None => return None,
            Enforcement::Bypass if count == 1 => ", but you can bypass it.",
            Enforcement::Bypass => ", but you can bypass them.",
            Enforcement::Enforced => ".",
        };
        Some(format!("{subject} fails {count} rule{}{end}", if count == 1 { "" } else { "s" }))
    }
}

/// The rules of a branch, the strictest of each kind.
#[derive(Clone, Debug, Default)]
pub struct BranchRules {
    basic: Enforcement,
    creation: Enforcement,
    signatures: Enforcement,
    pull_request: Enforcement,
    message: Vec<TextRule>,
    author_email: Vec<TextRule>,
    branch_name: Vec<TextRule>,
}

impl BranchRules {
    /// `bypasses` says for each ruleset whether the account always bypasses
    /// it. A rule of a ruleset that couldn't be read is left out.
    pub fn new(rules: &[RawRule], bypasses: &HashMap<u64, bool>, signs_commits: bool) -> Self {
        let mut all = Self::default();
        for rule in rules {
            let Some(bypasses) = bypasses.get(&rule.ruleset_id) else { continue };
            let enforcement = if *bypasses { Enforcement::Bypass } else { Enforcement::Enforced };
            match rule.kind.as_str() {
                "update" | "required_deployments" | "required_status_checks" => all.basic.raise(enforcement),
                "creation" => all.creation.raise(enforcement),
                "required_signatures" if !signs_commits => all.signatures.raise(enforcement),
                "pull_request" => all.pull_request.raise(enforcement),
                "commit_message_pattern" => all.message.extend(TextRule::new(rule, enforcement)),
                "commit_author_email_pattern" => all.author_email.extend(TextRule::new(rule, enforcement)),
                "branch_name_pattern" => all.branch_name.extend(TextRule::new(rule, enforcement)),
                _ => {}
            }
        }
        all
    }

    pub fn has_message_rules(&self) -> bool {
        !self.message.is_empty()
    }

    pub fn message_failures(&self, message: &str) -> RuleFailures {
        RuleFailures::of(&self.message, message)
    }

    pub fn author_failures(&self, email: &str) -> RuleFailures {
        RuleFailures::of(&self.author_email, email)
    }

    /// Whether a branch of this name can be made on GitHub.
    pub fn publishing(&self, branch: &str) -> Enforcement {
        self.creation.max(RuleFailures::of(&self.branch_name, branch).enforcement())
    }

    fn pushing(&self) -> Enforcement {
        self.basic.max(self.pull_request)
    }
}

/// What the account can do on a branch.
#[derive(Clone, Debug, Default)]
pub struct Protection {
    pub is_protected: bool,
    /// None where rules don't apply.
    pub rules: Option<BranchRules>,
}

/// Why commits made here may not reach GitHub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitWarning {
    NoWriteAccess,
    Protected,
    Publishing { can_bypass: bool },
    Signatures { can_bypass: bool },
    Pushing { can_bypass: bool },
}

impl CommitWarning {
    pub fn is_error(self) -> bool {
        matches!(self, Self::Publishing { can_bypass: false } | Self::Signatures { can_bypass: false } | Self::Pushing { can_bypass: false })
    }

    /// Whether another branch would help.
    pub fn offers_switching(self) -> bool {
        matches!(self, Self::Protected | Self::Publishing { can_bypass: false } | Self::Pushing { can_bypass: false })
    }

    /// The words before and after the repository's or branch's name.
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::NoWriteAccess => ("You don't have write access to ", "."),
            Self::Protected => ("", " is a protected branch."),
            Self::Publishing { can_bypass: true } => ("Repository rules restrict publishing ", ", but you can bypass them."),
            Self::Publishing { .. } => ("Repository rules don't allow publishing ", "."),
            Self::Signatures { can_bypass: true } => ("Repository rules require signed commits on ", ", but you can bypass them."),
            Self::Signatures { .. } => ("Repository rules require signed commits on ", "."),
            Self::Pushing { can_bypass: true } => ("Repository rules restrict pushing to ", ", but you can bypass them."),
            Self::Pushing { .. } => ("Repository rules don't allow pushing to ", "."),
        }
    }

    pub fn message(self, name: &str) -> String {
        let (before, after) = self.text();
        format!("{before}{name}{after}")
    }
}

impl Protection {
    /// The first thing in a commit's way: enforced rules before those the
    /// account can bypass.
    pub fn warning(&self, branch: &str, is_published: bool, has_changes: bool) -> Option<CommitWarning> {
        if self.is_protected && has_changes {
            return Some(CommitWarning::Protected);
        }
        let rules = self.rules.as_ref()?;
        let publishing = if is_published { Enforcement::None } else { rules.publishing(branch) };
        let warning = |level| {
            let can_bypass = level == Enforcement::Bypass;
            [
                (publishing, CommitWarning::Publishing { can_bypass }),
                (rules.signatures, CommitWarning::Signatures { can_bypass }),
                (rules.pushing(), CommitWarning::Pushing { can_bypass }),
            ]
            .into_iter()
            .find(|(enforcement, _)| *enforcement == level)
            .map(|(_, warning)| warning)
        };
        warning(Enforcement::Enforced).or_else(|| warning(Enforcement::Bypass))
    }

    /// Why GitHub would refuse a commit made now.
    pub fn refusal(&self, branch: &str, is_published: bool, message: &str, author_email: Option<&str>) -> Option<String> {
        let rules = self.rules.as_ref()?;
        if rules.pushing() == Enforcement::Enforced {
            return Some(CommitWarning::Pushing { can_bypass: false }.message(branch));
        }
        if rules.signatures == Enforcement::Enforced {
            return Some(CommitWarning::Signatures { can_bypass: false }.message(branch));
        }
        let failures = rules.message_failures(message);
        if failures.enforcement() == Enforcement::Enforced {
            return failures.summary("This commit message");
        }
        if let Some(email) = author_email {
            let failures = rules.author_failures(email);
            if failures.enforcement() == Enforcement::Enforced {
                return failures.summary(&format!("Your commit email, {email},"));
            }
        }
        (!is_published && rules.publishing(branch) == Enforcement::Enforced)
            .then(|| CommitWarning::Publishing { can_bypass: false }.message(branch))
    }
}

/// What the sheets that name a branch say of its name, and whether it's
/// only a warning.
pub fn branch_name_message(name: &str, publishing: Enforcement) -> Option<(String, bool)> {
    match publishing {
        Enforcement::None => None,
        Enforcement::Bypass => Some((format!("Repository rules restrict a branch named “{name}”, but you can bypass them."), true)),
        Enforcement::Enforced => Some((format!("Repository rules don't allow a branch named “{name}”."), false)),
    }
}

impl Api<'_> {
    /// Whether this server has repository rules.
    pub fn has_rules(&self) -> bool {
        is_dot_com(self.endpoint) || is_ghe(self.endpoint)
    }

    fn repository_path(owner: &str, name: &str) -> String {
        format!("repos/{}/{}", encode_component(owner), encode_component(name))
    }

    /// Whether the branch is protected from the account's pushes. One that
    /// can't be asked about isn't.
    pub fn is_branch_protected(&self, owner: &str, name: &str, branch: &str) -> bool {
        let path = format!("{}/branches/{}/push_control", Self::repository_path(owner, name), encode_component(branch));
        self.get::<PushControl>(&path, Some(PUSH_CONTROL_ACCEPT))
            .is_ok_and(|c| !c.allow_actor || !c.required_status_checks.is_empty() || c.required_approving_review_count > 0)
    }

    /// The rules for a branch, whether or not GitHub has it. None apply
    /// where they can't be read.
    pub fn branch_rules(&self, owner: &str, name: &str, branch: &str) -> Vec<RawRule> {
        let path = format!("{}/rules/branches/{}", Self::repository_path(owner, name), encode_component(branch));
        self.get(&path, None).unwrap_or_default()
    }

    /// Reads the rulesets of `rules` that `known` doesn't have yet.
    pub fn read_rulesets(&self, owner: &str, name: &str, rules: &[RawRule], known: &mut HashMap<u64, bool>) {
        #[derive(Deserialize)]
        struct Ruleset {
            current_user_can_bypass: String,
        }
        for rule in rules {
            if known.contains_key(&rule.ruleset_id) {
                continue;
            }
            let path = format!("{}/rulesets/{}", Self::repository_path(owner, name), rule.ruleset_id);
            let read: Result<Ruleset, ApiError> = self.get(&path, None);
            if let Ok(ruleset) = read {
                known.insert(rule.ruleset_id, ruleset.current_user_can_bypass == "always");
            }
        }
    }

    /// Forks a repository to the account.
    pub fn fork(&self, owner: &str, name: &str) -> Result<crate::FullRepository, ApiError> {
        crate::http::parsed(&self.request(crate::Method::Post, &format!("{}/forks", Self::repository_path(owner, name)), None)?)
    }
}
