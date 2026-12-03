// Ported from desktop/app/src/lib/managed-commit-identity.ts (the
// environment) and lib/git/repository-operation.ts (`gitCommandNeedsIdentity`).
//
// A repository can commit with a name and email other than git's configured
// ones: the app supplies them per repository (`GitRuntime.commitIdentity`),
// and `git()` passes them to the commands that record or report an identity
// as `GIT_AUTHOR_*` and `GIT_COMMITTER_*`. Git's configuration is never
// written, so other git tools keep their own identity.

import Foundation

/// A name and email to commit with in place of git's configured ones.
public struct CommitIdentityOverride: Sendable, Equatable {
    public let name: String
    public let email: String

    public init(name: String, email: String) {
        self.name = name
        self.email = email
    }

    /// The variables that make git use the identity as author and committer.
    public var environment: [String: String?] {
        [
            "GIT_AUTHOR_NAME": name,
            "GIT_AUTHOR_EMAIL": email,
            "GIT_COMMITTER_NAME": name,
            "GIT_COMMITTER_EMAIL": email,
        ]
    }
}

/// Where the identity of commits made at a path comes from.
public enum CommitIdentitySource: Sendable, Equatable {
    /// Git's own configuration and environment.
    case gitConfiguration
    /// The name and email given.
    case override(CommitIdentityOverride)
    /// An override applies but there's none to use; the message says why and
    /// what to do. Commands that record an identity fail with it rather than
    /// fall back to git's configuration.
    case unavailable(String)
}

/// Supplies the identity to commit with at a path. The app implements this
/// with its accounts' identities; see `GitRuntime.commitIdentity`.
public protocol GitCommitIdentityProvider: Sendable {
    func commitIdentitySource(atPath path: String) async -> CommitIdentitySource
}

/// A command that records an identity ran where an override applies but
/// there's none to use (`CommitIdentitySource.unavailable`).
public struct CommitIdentityUnavailableError: Error, Equatable, LocalizedError, CustomStringConvertible {
    public let message: String

    public init(_ message: String) {
        self.message = message
    }

    public var description: String { message }
    public var errorDescription: String? { message }
}

/// The variables an identity is made of.
public let commitIdentityEnvironmentKeys = [
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
]

/// The identity variables for running `args` at `path`: the override's, or
/// none when git's own identity applies, the command records no identity, or
/// `env` already holds a whole identity (every key, set or removed), which
/// wins.
///
/// - Throws: `CommitIdentityUnavailableError` when the command records an
///   identity and an override applies but there's none to use.
public func commitIdentityEnvironment(
    _ args: [String],
    path: String,
    env: [String: String?]? = nil,
    runtime: GitRuntime = .current
) async throws -> [String: String?] {
    guard let provider = runtime.commitIdentity, gitCommandUsesCommitIdentity(args) else {
        return [:]
    }
    if let env, commitIdentityEnvironmentKeys.allSatisfy({ env.keys.contains($0) }) {
        return [:]
    }
    switch await provider.commitIdentitySource(atPath: path) {
    case .gitConfiguration:
        return [:]
    case .override(let identity):
        return identity.environment
    case .unavailable(let message):
        throw CommitIdentityUnavailableError(message)
    }
}

/// The index of git's subcommand in `args`, after its own options (`-c
/// name=value`, `-C path`, `--git-dir path`, `--no-optional-locks`, ...).
func gitCommandIndex(_ args: [String]) -> Int {
    var index = 0
    while index < args.count, args[index].hasPrefix("-") {
        let option = args[index]
        index += 1
        if ["-c", "-C", "--git-dir", "--work-tree", "--namespace", "--config-env"].contains(option) {
            index += 1
        }
    }
    return index
}

/// Commands that never write an author or committer into an object, and
/// don't report one. Their reflog entries carry git's own identity.
private let identityFreeCommands: Set<String> = [
    "add", "apply", "blame", "branch", "cat-file", "check-attr", "check-ignore", "checkout", "checkout-index",
    "clean", "clone", "commit-graph", "config", "count-objects", "credential", "describe", "diff", "diff-files",
    "diff-index", "diff-tree", "fetch", "fmt-merge-msg", "for-each-ref", "format-patch", "gc", "hash-object", "hook",
    "init", "interpret-trailers", "lfs", "log", "ls-files", "ls-remote", "ls-tree", "merge-base", "merge-tree",
    "mktree", "mv", "name-rev", "push", "read-tree", "reflog", "remote", "reset", "restore", "rev-list", "rev-parse",
    "rm", "shortlog", "show", "show-ref", "status", "stripspace", "submodule", "switch", "symbolic-ref",
    "update-index", "update-ref", "version", "worktree", "write-tree",
]

/// Whether running `args` records an author or committer (a commit, a tag,
/// a stash) or reports one (`var`). Any command not known to be free of
/// identities is taken to use one.
public func gitCommandUsesCommitIdentity(_ args: [String]) -> Bool {
    let index = gitCommandIndex(args)
    guard index < args.count else {
        return false
    }
    let command = args[index]
    if identityFreeCommands.contains(command) {
        return false
    }
    let parameters = args[(index + 1)...]
    switch command {
    case "merge", "rebase", "cherry-pick", "revert", "am":
        // Leaving a stopped operation makes no commit.
        return !parameters.contains { $0 == "--abort" || $0 == "--quit" }
    case "stash":
        // Only saving a stash makes commits.
        return !["apply", "branch", "clear", "drop", "list", "pop", "show"].contains(parameters.first ?? "")
    case "tag":
        return !parameters.contains { ["-d", "--delete", "-l", "--list"].contains($0) }
    default:
        return true
    }
}
