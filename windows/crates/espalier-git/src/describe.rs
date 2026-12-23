// Git's errors, told by what it prints (DugiteError.swift and
// getDescriptionForError in Core.swift): the ones it's known for get words
// of Espalier's, and the rest git's own.

use std::sync::LazyLock;

use regex::Regex;

use crate::GitError;

#[derive(Clone, Copy)]
enum Told {
    Says(&'static str),
    /// Git's own output says it best.
    AsIs,
    /// The value and the key of a setting git doesn't take.
    BadValue,
    StagedChanges,
}

const SIGN_IN: &str = "Authentication failed. Some common reasons:

- You're not signed in to your account. Sign in from Settings \u{25B8} Accounts.
- Your sign-in needs refreshing. Sign out, then sign in again.
- You don't have permission to access this repository.
- The repository is archived on GitHub. Check its settings to confirm you can still push to it.
- With SSH, your key isn't added to the SSH agent or isn't linked to your account.
- With SSH, the host key for your hosting service couldn't be verified.
- With a username and password, you may need a personal access token instead of your account password. Check your hosting service's documentation.";

/// What git prints for each error. The first that matches is the one.
const ERRORS: &[(&str, Told)] = &[
    (r#"fatal: bad (?:numeric|boolean) config value '(.+)' for '(.+)'"#, Told::BadValue),
    (r#"ERROR: ([\s\S]+?)\n+\[EPOLICYKEYAGE\]\n+fatal: Could not read from remote repository."#, Told::Says("The SSH key is unverified.")),
    (r#"fatal: Authentication failed for 'https?://"#, Told::Says(SIGN_IN)),
    (r#"fatal: Authentication failed"#, Told::Says(SIGN_IN)),
    (r#"fatal: Could not read from remote repository."#, Told::Says(SIGN_IN)),
    (r#"The requested URL returned error: 403"#, Told::Says(SIGN_IN)),
    (r#"fatal: [Tt]he remote end hung up unexpectedly"#, Told::Says("The remote disconnected. Check your internet connection and try again.")),
    (r#"fatal: unable to access '(.+)': Failed to connect to (.+): Host is down"#, Told::Says("The host is down. Check your internet connection and try again.")),
    (r#"Cloning into '(.+)'...\nfatal: unable to access '(.+)': Could not resolve host: (.+)"#, Told::Says("The host is down. Check your internet connection and try again.")),
    (r#"Resolve all conflicts manually, mark them as resolved with"#, Told::Says("The rebase stopped at conflicts. Resolve them to continue.")),
    (r#"error: could not revert "#, Told::Says("The revert has conflicts. Resolve them, then commit the changes to finish reverting.")),
    (r#"(Merge conflict|Automatic merge failed; fix conflicts and then commit the result)"#, Told::Says("The merge has conflicts. Resolve them, then commit the changes.")),
    (r#"fatal: repository '(.+)' not found"#, Told::Says("The repository can't be found. You may not have access to it, or it may have been deleted or renamed.")),
    (r#"ERROR: Repository not found"#, Told::Says("The repository can't be found. You may not have access to it, or it may have been deleted or renamed.")),
    (r#"\((non-fast-forward|fetch first)\)\nerror: failed to push some refs to '.*'"#, Told::Says("The remote has commits you don't have yet. Pull, then push again.")),
    (r#"error: unable to delete '(.+)': remote ref does not exist"#, Told::Says("Could not delete the branch. It was probably already deleted.")),
    (r#"\[remote rejected\] (.+) \(deletion of the current branch prohibited\)"#, Told::Says("The branch is the repository's default branch and cannot be deleted.")),
    (r#"error: could not revert .*\nhint: after resolving the conflicts, mark the corrected paths\nhint: with 'git add <paths>' or 'git rm <paths>'\nhint: and commit the result with 'git commit'"#, Told::Says("The revert has conflicts. Resolve them, then commit the changes to finish reverting.")),
    (r#"Applying: .*\nNo changes - did you forget to use 'git add'\?\nIf there is nothing left to stage, chances are that something else\n.*"#, Told::Says("There aren't any changes left to apply.")),
    (r#"There are no candidates for (rebasing|merging) among the refs that you just fetched.\nGenerally this means that you provided a wildcard refspec which had no\nmatches on the remote end."#, Told::Says("There aren't any remote branches that match the current branch.")),
    (r#"Your configuration specifies to merge with the ref '(.+)'\nfrom the remote, but no such ref was fetched."#, Told::Says("The remote branch does not exist.")),
    (r#"nothing to commit"#, Told::Says("There are no changes to commit.")),
    (r#"[Nn]o submodule mapping found in .gitmodules for path '(.+)'"#, Told::Says("A submodule was removed from .gitmodules, but the folder still exists in the repository. Delete the folder, commit the change, then try again.")),
    (r#"fatal: repository '(.+)' does not exist\nfatal: clone of '.+' into submodule path '(.+)' failed"#, Told::Says("A submodule points to a location that doesn't exist.")),
    (r#"Fetched in submodule path '(.+)', but it did not contain (.+). Direct fetching of that commit failed."#, Told::Says("A submodule points to a commit that doesn't exist.")),
    (r#"fatal: could not create work tree dir '(.+)'.*: Permission denied"#, Told::Says("Permission denied.")),
    (r#"merge: (.+) - not something we can merge"#, Told::Says("Git can't merge this.")),
    (r#"invalid upstream (.+)"#, Told::Says("Git can't rebase this.")),
    (r#"fatal: Non-fast-forward commit does not make sense into an empty head"#, Told::Says("This merge isn't a fast-forward, so it can't be done on a branch with no commits.")),
    (r#"error: (.+): (patch does not apply|already exists in working directory)"#, Told::Says("The requested changes conflict with one or more files in the repository.")),
    (r#"fatal: [Aa] branch named '(.+)' already exists.?"#, Told::Says("A branch with that name already exists.")),
    (r#"fatal: bad revision '(.*)'"#, Told::Says("Bad revision.")),
    (r#"fatal: [Nn]ot a git repository \(or any of the parent directories\): (.*)"#, Told::Says("This isn't a Git repository.")),
    (r#"fatal: refusing to merge unrelated histories"#, Told::Says("These branches have unrelated histories and can't be merged.")),
    (r#"[Tt]he .+ attribute should be .+ but is .+"#, Told::Says("A Git LFS setting in your global Git configuration doesn't have the value Git LFS expects.")),
    (r#"fatal: Branch rename failed"#, Told::Says("The branch could not be renamed.")),
    (r#"fatal: path '(.+)' does not exist .+"#, Told::Says("The path does not exist on disk.")),
    (r#"fatal: invalid object name '(.+)'."#, Told::Says("The object was not found in the Git repository.")),
    (r#"fatal: .+: '(.+)' is outside repository"#, Told::Says("This path isn't inside the repository.")),
    (r#"Another git process seems to be running in this repository"#, Told::Says("A lock file in the repository is blocking this operation.")),
    (r#"fatal: There is no merge to abort"#, Told::Says("There's no merge to abort.")),
    (r#"error: (?:Your local changes to the following|The following untracked working tree) files would be overwritten by checkout:"#, Told::Says("Switching branches would overwrite changes in your working directory. Commit or stash them first.")),
    (r#"You must edit all merge conflicts and then\nmark them as resolved using git add|fatal: Exiting because of an unresolved conflict"#, Told::Says("There are unresolved conflicts in the working directory.")),
    (r#"error: gpg failed to sign the data"#, Told::AsIs),
    (r#"CONFLICT \(modify/delete\): (.+) deleted in (.+) and modified in (.+)"#, Told::AsIs),
    (r#"error: GH001: "#, Told::Says("The push includes a file larger than GitHub's 100 MB limit. Remove the file from your history and try again.")),
    (r#"error: GH002: "#, Told::Says("A branch name can't be 40 hexadecimal characters, because Git uses that format for object IDs.")),
    (r#"error: GH003: Sorry, force-pushing to (.+) is not allowed."#, Told::Says("The remote rejected the force push to the current branch.")),
    (r#"error: GH005: Sorry, refs longer than (.+) bytes are not allowed"#, Told::Says("A ref cannot be longer than 255 characters.")),
    (r#"error: GH006: Protected branch update failed for (.+)\nremote: error: At least one approved review is required"#, Told::Says("This branch is protected, and changes to it need an approved review. Open a pull request for this branch instead.")),
    (r#"error: GH006: Protected branch update failed for (.+)\nremote: error: Cannot force-push to a protected branch"#, Told::Says("This branch is protected from force pushes.")),
    (r#"error: GH006: Protected branch update failed for (.+)\nremote: error: Cannot delete a protected branch"#, Told::Says("This branch is protected, so it can't be deleted from the remote.")),
    (r#"error: GH006: Protected branch update failed for (.+).\nremote: error: Required status check "(.+)" is expected"#, Told::Says("The remote rejected the push because a required status check hasn't passed.")),
    (r#"error: GH007: Your push would publish a private email address."#, Told::Says("These commits use an email address marked private on GitHub, so they can't be pushed. To push anyway, turn off \u{201C}Keep my email addresses private\u{201D} at https://github.com/settings/emails, push from Espalier, then turn the setting back on.")),
    (r#"error: could not lock config file (.+): File exists"#, Told::AsIs),
    (r#"error: remote (.+) already exists."#, Told::AsIs),
    (r#"fatal: tag '(.+)' already exists"#, Told::Says("A tag with that name already exists.")),
    (r#"error: Your local changes to the following files would be overwritten by merge:\n"#, Told::AsIs),
    (r#"error: cannot (pull with rebase|rebase): You have unstaged changes\.\n\s*error: [Pp]lease commit or stash them\."#, Told::AsIs),
    (r#"error: cannot (pull with rebase|rebase): (?:You have unstaged changes\.\n\s*error: additionally, your|Your) index contains uncommitted changes\.\n\s*error: [Pp]lease commit or stash them\."#, Told::StagedChanges),
    (r#"fatal: It seems that there is already a rebase-(?:merge|apply) directory"#, Told::Says("A rebase is already in progress. Finish or abort it first.")),
    (r#"fatal: It looks like 'git am' is in progress\. Cannot rebase\."#, Told::Says("Git is applying patches (git am). Finish or abort that in a terminal first.")),
    (r#"error: commit (.+) is a merge but no -m option was given"#, Told::AsIs),
    (r#"fatal: detected dubious ownership in repository at (.+)"#, Told::AsIs),
    (r#"fatal: path '(.+)' exists on disk, but not in '(.+)'"#, Told::AsIs),
    (r#"GITHUB PUSH PROTECTION[.\s\S]+Push cannot contain secrets"#, Told::AsIs),
];

static PATTERNS: LazyLock<Vec<(Regex, Told)>> = LazyLock::new(|| ERRORS.iter().map(|(p, told)| (Regex::new(p).expect("the patterns are valid"), *told)).collect());

/// What the user is told when git fails.
pub fn describe_error(error: &GitError) -> String {
    let GitError::Failed { stderr, .. } = error else {
        return error.to_string();
    };
    let own = || if stderr.trim().is_empty() { error.to_string() } else { stderr.trim().to_string() };
    let Some((pattern, told)) = PATTERNS.iter().find(|(pattern, _)| pattern.is_match(stderr)) else { return own() };
    match told {
        Told::Says(text) => (*text).into(),
        Told::AsIs => own(),
        Told::BadValue => {
            let found = pattern.captures(stderr);
            let part = |ix| found.as_ref().and_then(|c| c.get(ix)).map_or("", |m| m.as_str());
            format!("Git doesn't support the value \u{201C}{}\u{201D} for {} in your configuration.", part(1), part(2))
        }
        Told::StagedChanges => {
            let action = if stderr.contains("cannot pull with rebase:") { "pull with rebase" } else { "rebase" };
            format!("Can't {action} while you have uncommitted changes. Commit or stash them first.")
        }
    }
}

/// Git's own output, when that's what `describe_error` says.
pub fn raw_output(error: &GitError) -> Option<String> {
    let GitError::Failed { stderr, .. } = error else { return None };
    (!stderr.trim().is_empty() && describe_error(error) == stderr.trim()).then(|| stderr.trim().to_string())
}

pub(crate) fn is_sign_in_failure(error: &GitError) -> bool {
    describe_error(error) == SIGN_IN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(stderr: &str) -> String {
        describe_error(&GitError::Failed { name: "test".into(), exit_code: 1, stderr: stderr.into() })
    }

    #[test]
    fn an_error_is_told_by_what_git_printed() {
        assert_eq!(PATTERNS.len(), ERRORS.len());
        assert_eq!(told("ssh: no\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n"), SIGN_IN);
        assert_eq!(told("fatal: bad boolean config value 'maybe' for 'core.bare'"), "Git doesn't support the value \u{201C}maybe\u{201D} for core.bare in your configuration.");
        // Git's own words, all of them, for what isn't known.
        assert_eq!(told("fatal: one\nhint: two\n"), "fatal: one\nhint: two");
        let two = "error: cannot pull with rebase: You have unstaged changes.\nerror: additionally, your index contains uncommitted changes.\nerror: Please commit or stash them.";
        assert!(told(two).contains("pull with rebase"));
        // The reverted commit's summary can't make it another error.
        assert_eq!(told("error: could not revert 1a2b3c4... Merge conflict"), told("error: could not revert 1a2b3c4... Tides"));
    }
}
