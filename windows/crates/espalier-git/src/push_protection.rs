//! GitHub's secret scanning on a push: the secrets its refusal lists
//! (desktop's secret-scanning parser, by way of RemoteMessages.swift).

use std::sync::LazyLock;

use regex::Regex;

use crate::GitError;

/// Where a secret is: the commit, the file, and its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretLocation {
    pub sha: String,
    pub path: String,
    pub line: u64,
}

/// A secret GitHub found in the commits of a push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedSecret {
    /// GitHub's ID for it, the end of its bypass page's address.
    pub id: String,
    /// What it is, such as "GitHub Personal Access Token".
    pub description: String,
    pub locations: Vec<SecretLocation>,
    pub bypass_url: String,
    /// The user can't bypass it themselves, only ask to.
    pub requires_approval: bool,
}

impl DetectedSecret {
    /// The bypass page, when it's an `https` address on github.com or on
    /// `server`, the repository's own GitHub: any server can write the
    /// address.
    pub fn bypass_page(&self, server: Option<&str>) -> Option<String> {
        let url = url::Url::parse(&self.bypass_url).ok().filter(|u| u.scheme() == "https")?;
        let host = url.host_str()?;
        let server = server.and_then(|s| url::Url::parse(s).ok());
        let is_github = host == "github.com" || server.as_ref().and_then(|s| s.host_str()) == Some(host);
        is_github.then(|| url.to_string())
    }
}

static BLOCKED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"GITHUB PUSH PROTECTION[.\s\S]+Push cannot contain secrets").unwrap());
static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\x{2014}\x{2014} (?<description>.*?) \x{2014}+[\s\S]*?locations:(?<locations>(?:\s+- commit: [a-f0-9]{40}\s+path: [\s\S]*?)+).*?(?<url>https[\s\S]*?)\s",
    )
    .unwrap()
});
static LOCATIONS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"- commit: (?<sha>[a-f0-9]{40})\s+path: (?<path>.*?):(?<line>\d+)").unwrap());

/// The lines the remote printed.
pub(crate) fn remote_message(stderr: &str) -> String {
    stderr.lines().filter_map(|line| line.strip_prefix("remote: ")).collect::<Vec<_>>().join("\n") + "\n"
}

/// The secrets a push was refused for; None when it wasn't refused for any.
pub fn blocked_secrets(error: &GitError) -> Option<Vec<DetectedSecret>> {
    let GitError::Failed { stderr, .. } = error else { return None };
    BLOCKED.is_match(stderr).then(|| parse_secrets(&remote_message(stderr)))
}

fn parse_secrets(message: &str) -> Vec<DetectedSecret> {
    SECRETS
        .captures_iter(message)
        .map(|found| DetectedSecret {
            id: found["url"].rsplit('/').next().unwrap_or_default().into(),
            description: found["description"].into(),
            locations: LOCATIONS
                .captures_iter(&found["locations"])
                .map(|l| SecretLocation { sha: l["sha"].into(), path: l["path"].into(), line: l["line"].parse().unwrap_or(0) })
                .collect(),
            bypass_url: found["url"].into(),
            requires_approval: found[0].contains("request an exemption"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "1111111111111111111111111111111111111111";
    const SECOND: &str = "2222222222222222222222222222222222222222";
    const PAGE: &str = "https://github.com/octo-org/tides/security/secret-scanning/unblock-secret/2b4mZp";
    const ALLOW: &str = "To push, remove secret from commit(s) or follow this URL to allow the secret.";

    fn block(description: &str, locations: &[(&str, &str)], prompt: &str, url: &str) -> Vec<String> {
        let mut lines = vec![format!("      \u{2014}\u{2014} {description} {}", "\u{2014}".repeat(22)), "       locations:".into()];
        for (sha, path) in locations {
            lines.extend([format!("         - commit: {sha}"), format!("           path: {path}")]);
        }
        if !url.is_empty() {
            lines.extend(["    ".into(), format!("       (?) {prompt}"), format!("       {url}"), "    ".into(), String::new()]);
        }
        lines
    }

    /// What git prints: the remote's lines come padded.
    fn refusal(blocks: &[Vec<String>]) -> GitError {
        let mut lines: Vec<String> = [
            "error: GH013: Repository rule violations found for refs/heads/main.",
            "",
            "- GITHUB PUSH PROTECTION",
            "    Resolve the following violations before pushing again",
            "",
            "    - Push cannot contain secrets",
            "",
            "     (?) Learn how to resolve a blocked push",
            "     https://docs.github.com/code-security/secret-scanning",
            "    ",
        ]
        .map(String::from)
        .to_vec();
        lines.extend(blocks.concat());
        let remote: String = lines.iter().map(|l| format!("remote: {l}        \n")).collect();
        let stderr = format!("Writing objects: 100% (3/3), done.\n{remote}To https://github.com/octo-org/tides.git\n ! [remote rejected] main -> main (push declined due to repository rule violations)\n");
        GitError::Failed { name: "push".into(), exit_code: 1, stderr }
    }

    #[test]
    fn a_refused_push_names_each_secret_and_where_it_is() {
        let other = PAGE.replace("2b4mZp", "9xYz");
        let error = refusal(&[
            block("GitHub Personal Access Token", &[(FIRST, "README.md:4"), (SECOND, "config/my settings.yml:12")], ALLOW, PAGE),
            block("Slack API Token", &[(SECOND, ".env:8")], "To push, remove secret from commit(s) or follow this URL to request an exemption.", &other),
        ]);
        let secrets = blocked_secrets(&error).unwrap();
        let at = |sha: &str, path: &str, line| SecretLocation { sha: sha.into(), path: path.into(), line };
        assert_eq!(
            secrets,
            [
                DetectedSecret {
                    id: "2b4mZp".into(),
                    description: "GitHub Personal Access Token".into(),
                    locations: vec![at(FIRST, "README.md", 4), at(SECOND, "config/my settings.yml", 12)],
                    bypass_url: PAGE.into(),
                    requires_approval: false,
                },
                DetectedSecret { id: "9xYz".into(), description: "Slack API Token".into(), locations: vec![at(SECOND, ".env", 8)], bypass_url: other, requires_approval: true },
            ]
        );
    }

    #[test]
    fn other_refusals_have_no_secrets() {
        let protected = GitError::Failed { name: "push".into(), exit_code: 1, stderr: "remote: error: GH006: Protected branch update failed for refs/heads/main.\n".into() };
        assert_eq!(blocked_secrets(&protected), None);
        // Blocked, but no bypass page to tell one by.
        assert_eq!(blocked_secrets(&refusal(&[block("Token", &[(FIRST, "README.md:4")], "", "")])), Some(vec![]));
    }

    #[test]
    fn a_bypass_page_opens_only_on_the_repositorys_github() {
        let path = "/octo-org/tides/security/secret-scanning/unblock-secret/2abc";
        for (host, server, opens) in [
            ("https://github.com", Some("https://github.com"), true),
            ("https://github.com", None, true),
            ("https://GitHub.COM", None, true),
            ("https://ghe.example.com:8443", Some("https://ghe.example.com:8443"), true),
            ("https://octo.ghe.com", Some("https://octo.ghe.com"), true),
            ("https://ghe.example.com", Some("https://github.com"), false),
            ("https://ghe.example.com", None, false),
            ("https://github.com.example.com", None, false),
            ("https://gist.github.com", None, false),
            ("https://github.com@example.com", None, false),
            ("https://example.com#@github.com", None, false),
            ("http://github.com", None, false),
            ("httpsx://github.com", None, false),
            ("https:", None, false),
        ] {
            let secret = DetectedSecret { id: String::new(), description: String::new(), locations: vec![], bypass_url: format!("{host}{path}"), requires_approval: true };
            assert_eq!(secret.bypass_page(server).is_some(), opens, "{host} for {server:?}");
        }
    }
}
