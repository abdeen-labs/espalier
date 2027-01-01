// What went wrong when git failed, for the failures that have a way out
// (ErrorClassifier.swift, RemoteMessages.swift, SigningFailure.swift).

use std::sync::LazyLock;

use regex::Regex;

use crate::describe::is_sign_in_failure;
use crate::push_protection::remote_message;
use crate::GitError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The push changes this workflow file, which the token's scopes don't
    /// allow.
    WorkflowScope(String),
    /// The files uncommitted changes to which are in the way.
    LocalChanges(Vec<String>),
    /// The organization needs the sign-in authorized for SAML single sign-on.
    SamlSignIn(String),
    /// The organization hasn't approved Espalier.
    OAuthRestricted(String),
    /// The remote branch has commits the local one doesn't, or moved since.
    PushRejected,
    /// The files over GitHub's size limit, each with its size.
    FileTooLarge(Vec<String>),
    SignIn,
    Other,
}

static WORKFLOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^ ! \[remote rejected\] .*? -> .*? \(refusing to allow an OAuth App to create or update workflow `(.*?)` without `workflow` scope\)").unwrap()
});
static SAML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"'([^']+)' organization has enabled or enforced SAML SSO[\s\S]*?you must re-authorize").unwrap());
static RESTRICTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[`'"]?([^`'"\s]+)[`'"]?\s+organization\s+has\s+enabled\s+(?i:OAuth)\s+(?i:App)\s+access\s+restrictions"#).unwrap());
static OVERWRITES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:Your local changes to the following|The following untracked working tree) files would be (?:overwritten|removed) by|cannot (?:pull with rebase|rebase): (?:You have unstaged changes|Your index contains uncommitted changes)")
        .unwrap()
});
static TOO_LARGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^remote:\serror:\sFile\s(.*); this exceeds GitHub's file size limit of 100.00 MB").unwrap());

/// What a failure is, the first of these it matches.
pub fn failure(error: &GitError) -> Failure {
    let GitError::Failed { stderr, .. } = error else { return Failure::Other };
    let first = |regex: &Regex, text: &str| regex.captures(text).map(|c| c[1].to_string());
    let remote = remote_message(stderr);
    if let Some(path) = first(&WORKFLOW, stderr) {
        return Failure::WorkflowScope(path);
    }
    if OVERWRITES.is_match(stderr) {
        // Git lists the files, each after a tab.
        return Failure::LocalChanges(stderr.lines().filter_map(|l| l.strip_prefix('\t')).map(|f| f.trim_end().to_string()).collect());
    }
    if let Some(organization) = first(&SAML, &remote).filter(|_| is_sign_in_failure(error)) {
        return Failure::SamlSignIn(organization);
    }
    if let Some(organization) = first(&RESTRICTED, &remote) {
        return Failure::OAuthRestricted(organization);
    }
    let is_stale = stderr.contains("[rejected]") && stderr.contains(" (stale info)") && stderr.contains("error: failed to push some refs");
    if is_stale || (stderr.contains("[rejected]") && (stderr.contains("(non-fast-forward)") || stderr.contains("(fetch first)"))) {
        return Failure::PushRejected;
    }
    if stderr.contains("error: GH001: ") {
        let files = TOO_LARGE.captures_iter(stderr).map(|c| match c[1].rsplit_once("is ") {
            Some((path, size)) => format!("{path}({size})"),
            None => c[1].to_string(),
        });
        return Failure::FileTooLarge(files.collect());
    }
    if is_sign_in_failure(error) { Failure::SignIn } else { Failure::Other }
}

fn capture(text: &str, pattern: &'static str) -> Option<String> {
    Some(Regex::new(pattern).ok()?.captures(text)?[1].to_string())
}

/// Why a commit or a tag (`noun`) couldn't be signed; None when signing
/// isn't what failed.
pub fn signing_failure(error: &GitError, noun: &str) -> Option<String> {
    let GitError::Failed { stderr, .. } = error else { return None };
    let has = |text: &str| stderr.contains(text);
    let program = capture(stderr, r"error: cannot (?:run|spawn) ([^:\n]+(?::[\\/][^:\n]+)?): No such file or directory").or_else(|| capture(stderr, r"cannot exec '([^'\n]+)': No such file or directory"));
    let not_run = |program: String| {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(&program).trim_end_matches(".exe").to_string();
        match name.as_str() {
            "gpg" => format!("Git couldn't find gpg, which signs your {noun}s. Install GnuPG (for example, Gpg4win), or set gpg.program in your Git configuration to gpg's full path."),
            "gpgsm" => format!("Git couldn't find gpgsm, which signs your {noun}s with your X.509 certificate. Install GnuPG, or set gpg.x509.program in your Git configuration to gpgsm's full path."),
            _ => format!("Git couldn't run {program}, which signs your {noun}s. Check that it's installed, and that your Git configuration names it by its full path."),
        }
    };
    if has("gpg failed to sign the data") {
        if let Some(program) = program {
            return Some(not_run(program));
        }
        // The prompt GPG started, before what it said: pinentry-tty reports a
        // missing terminal as a cancellation.
        let pinentry = capture(stderr, r"\[GNUPG:\] PINENTRY_LAUNCHED \d+ (\S+)").filter(|flavor| flavor == "curses" || flavor == "tty");
        return Some(if let Some(flavor) = pinentry {
            format!("GPG needs your key's passphrase, but its passphrase prompt (pinentry-{flavor}) only works in a terminal. Set a prompt that opens a window, such as pinentry-qt, as pinentry-program in gpg-agent.conf in your GnuPG folder, then run gpgconf --kill gpg-agent in a terminal.")
        } else if has("No pinentry") {
            "GPG couldn't start its passphrase prompt. Check pinentry-program in gpg-agent.conf in your GnuPG folder.".into()
        } else if has("Operation cancelled") {
            format!("The {noun} wasn't signed because the passphrase prompt was closed.")
        } else if has("Bad passphrase") {
            "The passphrase for your signing key was wrong, or none was entered.".into()
        } else if let Some(key) = capture(stderr, r#"skipped "([^"\n]+)": Unusable secret key"#) {
            format!("GPG can't sign with {key}: the key has expired or has been revoked. Renew it, or set user.signingkey in your Git configuration to another key.")
        } else if has("No agent running") || has("can't connect to the gpg-agent") || has("can't connect to the agent") {
            "GPG couldn't reach gpg-agent, which keeps your secret keys. Run gpgconf --launch gpg-agent in a terminal to see why it doesn't start.".into()
        } else if let Some(key) = capture(stderr, r#"skipped "([^"\n]+)": No secret key"#).or_else(|| capture(stderr, r"can't sign using '([^'\n]+)': No public key")) {
            format!("GPG has no secret key for {key}. Set user.signingkey in your Git configuration to the ID of the key you sign with, or import that key into GPG.")
        } else if has("No secret key") {
            "GPG has no secret key to sign with. Set user.signingkey in your Git configuration to your key's ID.".into()
        } else {
            format!("Git couldn't sign the {noun}.")
        });
    }
    if has("user.signingKey needs to be set for ssh signing") || has("either user.signingkey or gpg.ssh.defaultKeyCommand needs to be configured") {
        return Some("Signing with SSH is on, but no key is set to sign with. Set user.signingkey in your Git configuration to your public key's path.".into());
    }
    if !has("failed to write commit object") && !has("unable to sign the tag") {
        return None;
    }
    if let Some(program) = program {
        return Some(not_run(program));
    }
    if has("Couldn't get agent socket") {
        return Some("Your signing key is set as a key in your SSH agent, but Espalier can't reach an agent. Make sure the agent runs, or set user.signingkey to the key's file.".into());
    }
    if has("Couldn't find key in agent") {
        return Some("Your SSH agent doesn't have your signing key. Add it with ssh-add, or set user.signingkey to the key's file.".into());
    }
    if has("incorrect passphrase supplied to decrypt private key") {
        return Some("The passphrase for your signing key was wrong, or none was entered.".into());
    }
    if let Some(path) = capture(stderr, r#"No private key found for public key "([^"\n]+)""#) {
        return Some(format!("Git couldn't find the private key for {path}: your SSH agent doesn't have it, and it isn't next to the public key."));
    }
    let path = capture(stderr, r"Couldn't load public key ([^\n]+): No such file or directory")?;
    Some(format!("Git couldn't find {path}, the SSH key user.signingkey names."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(stderr: &str) -> GitError {
        GitError::Failed { name: "push".into(), exit_code: 1, stderr: stderr.into() }
    }

    #[test]
    fn failures_with_a_way_out_are_recognized() {
        let cases = [
            (
                "a workflow file",
                " ! [remote rejected] main -> main (refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)\nerror: failed to push some refs to 'x'\n",
                Failure::WorkflowScope(".github/workflows/ci.yml".into()),
            ),
            (
                "SAML",
                "remote: The 'tides' organization has enabled or enforced SAML SSO. To access\nremote: this repository, you must re-authorize the OAuth Application.\nfatal: unable to access 'x': The requested URL returned error: 403\n",
                Failure::SamlSignIn("tides".into()),
            ),
            (
                "SAML words in a push that failed otherwise",
                "remote: The 'tides' organization has enabled or enforced SAML SSO, you must re-authorize\nfatal: something else\n",
                Failure::Other,
            ),
            (
                "an organization's restrictions",
                "remote: Although you appear to have the correct authorization credentials,\nremote: the `tides` organization has enabled OAuth App access restrictions\nfatal: unable to access 'x': The requested URL returned error: 403\n",
                Failure::OAuthRestricted("tides".into()),
            ),
            ("newer commits", " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'x'\n", Failure::PushRejected),
            ("behind", " ! [rejected]        main -> main (non-fast-forward)\nerror: failed to push some refs to 'x'\n", Failure::PushRejected),
            ("a stale lease", " ! [rejected]        main -> main (stale info)\nerror: failed to push some refs to 'x'\n", Failure::PushRejected),
            (
                "a large file",
                "remote: error: File a is b.bin is 120.00 MB; this exceeds GitHub's file size limit of 100.00 MB\nremote: error: GH001: Large files detected.\n",
                Failure::FileTooLarge(vec!["a is b.bin (120.00 MB)".into()]),
            ),
            (
                "changes in the way",
                "error: Your local changes to the following files would be overwritten by merge:\n\tsrc/a b.txt\n\tc.txt\nPlease commit your changes or stash them before you merge.\nAborting\n",
                Failure::LocalChanges(vec!["src/a b.txt".into(), "c.txt".into()]),
            ),
            ("signing in", "fatal: Authentication failed for 'https://github.com/x/y.git/'\n", Failure::SignIn),
            ("anything else", "fatal: bad object\n", Failure::Other),
        ];
        for (case, stderr, expected) in cases {
            assert_eq!(failure(&failed(stderr)), expected, "{case}");
        }
    }

    #[test]
    fn a_signing_failure_is_told_from_others() {
        let cases = [
            ("no gpg", "error: cannot spawn C:/tools/gpg.exe: No such file or directory\nerror: gpg failed to sign the data\n", Some("find gpg,")),
            ("an unknown key", "gpg: skipped \"DEADBEEF\": No secret key\nerror: gpg failed to sign the data\n", Some("DEADBEEF")),
            ("a terminal's prompt", "[GNUPG:] PINENTRY_LAUNCHED 19687 curses 1.3.3\ngpg: Operation cancelled\nerror: gpg failed to sign the data\n", Some("pinentry-curses")),
            ("a missing SSH key", "error: Couldn't load public key C:/keys/id.pub: No such file or directory?\nfatal: failed to write commit object\n", Some("C:/keys/id.pub")),
            ("a commit that failed otherwise", "fatal: failed to write commit object\n", None),
            ("not signing", "error: nothing\n", None),
        ];
        for (case, stderr, part) in cases {
            let told = signing_failure(&failed(stderr), "commit");
            assert_eq!(told.is_some(), part.is_some(), "{case}");
            assert!(told.unwrap_or_default().contains(part.unwrap_or_default()), "{case}");
        }
    }
}
