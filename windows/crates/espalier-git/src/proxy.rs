//! Git's proxy: the one Windows' settings name for the remote a run talks
//! to (envForProxy in Environment.swift). Git's own `http.proxy` wins.

use std::path::Path;

use crate::{ExecOptions, GitRuntime};

/// The remote a run may talk to: a URL or a remote's name.
fn remote_of<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut rest = args;
    while let ["-c", _, after @ ..] = rest {
        rest = after;
    }
    let (name, arguments) = rest.split_first()?;
    match *name {
        "fetch" | "pull" | "push" | "clone" | "ls-remote" => {
            let after = arguments.iter().position(|a| *a == "--").map_or(arguments, |at| &arguments[at + 1..]);
            let remote = after.iter().copied().find(|a| !a.starts_with('-')).unwrap_or("origin");
            // From the repository itself.
            (remote != ".").then_some(remote)
        }
        // These fetch large files or submodules.
        "checkout" | "revert" | "submodule" | "lfs" => Some("origin"),
        _ => None,
    }
}

impl GitRuntime {
    pub(crate) fn proxy_variable(&self, args: &[&str], path: &Path, options: &ExecOptions) -> Option<(String, String)> {
        let remote = remote_of(args).filter(|_| espalier_proxy::may_apply())?;
        if remote.contains("://") {
            return espalier_proxy::variable_for(remote);
        }
        // With the user's `url.….insteadOf`.
        let quiet = ExecOptions { env: options.env.clone(), is_background: true, uses_own_helpers: true, ..Default::default() };
        let output = self.git(&["ls-remote", "--get-url", "--", remote], path, "getRemoteURL", &quiet).ok()?;
        espalier_proxy::variable_for(output.stdout_text().trim())
    }
}

#[cfg(test)]
mod tests {
    use super::remote_of;

    #[test]
    fn a_run_names_the_remote_it_talks_to() {
        let cases: &[(&[&str], Option<&str>)] = &[
            (&["fetch", "--prune", "--", "upstream"], Some("upstream")),
            (&["-c", "rebase.backend=merge", "pull", "--ff", "origin"], Some("origin")),
            (&["push", "--", "fork", "main:main"], Some("fork")),
            (&["-c", "a=b", "clone", "--progress", "--", "https://git.example/a", "C:\\a"], Some("https://git.example/a")),
            (&["fetch", ".", "--stdin"], None),
            (&["checkout", "main", "--"], Some("origin")),
            (&["status"], None),
        ];
        for (args, expected) in cases {
            assert_eq!(remote_of(args), *expected, "{args:?}");
        }
    }
}
