// Ported from desktop/app/src/lib/git/remote.ts

import EspalierSupport
import Foundation

/// The error `getRemotes` throws for a remote URL setting without a value.
public struct RemoteConfigurationError: Error, Equatable, CustomStringConvertible, LocalizedError {
    public let message: String

    public var description: String { message }
    public var errorDescription: String? { message }
}

/// List the remotes, sorted alphabetically by `name`, for a repository.
///
/// Returns the first fetch URL for each remote, with Git's URL rewrites applied.
/// Remotes without a fetch URL are omitted.
public func getRemotes(_ repository: Repository) async throws -> [Remote] {
    // Run the repository check and config query concurrently. Config queries
    // also work outside repositories, so we still check `rev-parse` first
    // before trusting the config result.
    var configOptions = GitExecutionOptions(
        // Git returns 1 when no keys match, including in a new repository.
        successExitCodes: [0, 1]
    )
    // The pattern's `.` matches a name that isn't UTF-8 only without a
    // UTF-8 locale.
    configOptions.addsDefaultLocale = false

    async let gitDirTask = git(
        ["rev-parse", "--git-dir"],
        repository.path,
        "getRemotes",
        options: GitExecutionOptions(expectedErrors: [.notAGitRepository])
    )
    async let configTask = git(
        ["config", "--null", "--get-regexp", "^(remote\\..+\\.url|url\\..+\\.insteadof)$"],
        repository.path,
        "getRemotes",
        options: configOptions
    )

    let result = try await gitDirTask
    if result.gitError == .notAGitRepository {
        return []
    }
    let config = try await configTask

    // Names compare as their UTF-8 bytes, as JavaScript's `Set` compares code
    // units; Swift's `String` equality would merge canonically equivalent
    // names. For each remote, keep its first non-empty fetch URL after any
    // empty reset (matching `git ls-remote --get-url`).
    var firstURLByName: [[UInt8]: (name: String, url: String)] = [:]
    var hasInsteadOf = false

    // Output is key<LF>value<NUL>. The trailing NUL creates an empty split element.
    // Only the first LF separates the key and value; later LFs belong to the URL.
    let remotePrefix = Array("remote.".utf8)
    let urlSuffix = Array(".url".utf8)
    let urlPrefix = Array("url.".utf8)

    var entries = config.stdoutData.split(separator: 0, omittingEmptySubsequences: false)
    if !entries.isEmpty {
        entries.removeLast()
    }
    for entry in entries {
        if entry.starts(with: urlPrefix) {
            if let separator = entry.firstIndex(of: 0x0A) {
                if entry.index(after: separator) < entry.endIndex {
                    hasInsteadOf = true
                }
            } else {
                hasInsteadOf = true
            }
            continue
        }

        guard entry.starts(with: remotePrefix) else {
            continue
        }

        // A valueless setting has no LF, unlike an explicitly empty URL value.
        guard let separator = entry.firstIndex(of: 0x0A) else {
            throw RemoteConfigurationError(message: "Remote URL configuration is missing a value")
        }

        // The name between `remote.` and `.url`.
        let key = entry[entry.startIndex..<separator]
        let nameStart = key.startIndex + remotePrefix.count
        let nameEnd = separator - urlSuffix.count
        let nameBytes = nameStart < nameEnd ? Array(key[nameStart..<nameEnd]) : []
        let name = String(decoding: nameBytes, as: UTF8.self)
        let nameKey = Array(name.utf8)

        let valueStart = entry.index(after: separator)
        if valueStart == entry.endIndex {
            // An empty URL entry clears any URLs previously configured for this remote.
            firstURLByName[nameKey] = nil
        } else if firstURLByName[nameKey] == nil {
            let url = String(decoding: entry[valueStart..<entry.endIndex], as: UTF8.self)
            firstURLByName[nameKey] = (name: name, url: url)
        }
    }

    let sorted = firstURLByName.values.sorted { $0.name.utf16.lexicographicallyPrecedes($1.name.utf16) }

    // Without `url.*.insteadOf` rules, the first configured fetch URL is
    // already the exact URL `git ls-remote --get-url` would return.
    if !hasInsteadOf {
        return sorted.map { Remote(name: $0.name, url: $0.url) }
    }

    // With `insteadOf` rules present, let Git apply rewrites in parallel.
    return try await withThrowingTaskGroup(of: (Int, Remote).self) { group in
        for (index, item) in sorted.enumerated() {
            group.addTask {
                let result = try await git(
                    [
                        "-c",
                        "transfer.credentialsInUrl=allow",
                        "ls-remote",
                        "--get-url",
                        "--",
                        item.name,
                    ],
                    repository.path,
                    "getRemotes"
                )
                return (index, Remote(name: item.name, url: dropLastCodeUnit(result.stdout)))
            }
        }
        var results = [Remote?](repeating: nil, count: sorted.count)
        for try await (index, remote) in group {
            results[index] = remote
        }
        return results.compactMap { $0 }
    }
}

/// The names of the repository's remotes (`git remote`), in git's order;
/// none outside a repository.
public func getRemoteNames(_ repository: Repository) async throws -> [String] {
    let result = try await git(
        ["remote"],
        repository.path,
        "getRemoteNames",
        options: GitExecutionOptions(expectedErrors: [.notAGitRepository])
    )

    if result.gitError == .notAGitRepository {
        return []
    }

    // A remote's name can't contain a line feed.
    return JSCompat.split(result.stdout, "\n").filter { !$0.isEmpty }
}

/// Add a new remote with the given URL.
@discardableResult
public func addRemote(_ repository: Repository, _ name: String, _ url: String) async throws -> Remote {
    try await git(["remote", "add", "--", name, url], repository.path, "addRemote")

    return Remote(name: name, url: url)
}

/// Renames the remote `name` to `newName` (`git remote rename`). Git moves
/// the remote's configuration, its remote-tracking branches, and the
/// branches' tracking configuration with it.
///
/// - Throws: When there's no such remote, or `newName` is taken.
public func renameRemote(_ repository: Repository, _ name: String, _ newName: String) async throws {
    try await git(["remote", "rename", "--", name, newName], repository.path, "renameRemote")
}

/// Removes an existing remote, or silently errors if it doesn't exist
public func removeRemote(_ repository: Repository, _ name: String) async throws {
    try await git(
        ["remote", "remove", "--", name],
        repository.path,
        "removeRemote",
        options: GitExecutionOptions(successExitCodes: [0, 2, 128])
    )
}

/// Changes the URL for the remote that matches the given name
@discardableResult
public func setRemoteURL(_ repository: Repository, _ name: String, _ url: String) async throws -> Bool {
    try await git(
        ["remote", "set-url", "--", name, url],
        repository.path,
        "setRemoteURL"
    )
    return true
}

/// Get the first fetch URL for the remote, with Git's URL rewrites applied.
///
/// Returns nil if the remote could not be found. The returned URL excludes
/// Git's output terminator but preserves whitespace belonging to the URL.
public func getRemoteURL(_ repository: Repository, _ name: String) async throws -> String? {
    let result = try await git(
        ["remote", "get-url", "--", name],
        repository.path,
        "getRemoteURL",
        options: GitExecutionOptions(
            // 2 means a missing remote; 128 can also mean malformed configuration.
            successExitCodes: [0, 2],
            expectedErrors: [.notAGitRepository]
        )
    )

    if result.exitCode != 0 {
        return nil
    }

    // The URL itself may end in LF, so strip exactly one output terminator.
    return dropLastCodeUnit(result.stdout)
}

/// Update the HEAD ref of the remote, which is the default branch.
///
/// - Parameter isBackgroundTask: Whether the fetch is being performed as a
///   background task as opposed to being user initiated
public func updateRemoteHEAD(_ repository: Repository, _ remote: Remote, _ isBackgroundTask: Bool) async throws {
    var options = GitExecutionOptions(
        env: await envForRemoteOperation(remote.url),
        successExitCodes: [0, 1, 128],
        isBackgroundTask: isBackgroundTask
    )
    // It asks the remote: cancelling stops the transport too, as `fetch`
    // does.
    options.killsProcessGroup = true

    try await git(
        ["remote", "set-head", "-a", "--", remote.name],
        repository.path,
        "updateRemoteHEAD",
        options: options
    )
}

/// The branch a remote's HEAD points to (its default branch), without the
/// remote's namespace: `main` for `refs/remotes/origin/main`.
public func getRemoteHEAD(_ repository: Repository, _ remote: String) async throws -> String? {
    let remoteNamespace = "refs/remotes/\(remote)/"
    let match = try await getSymbolicRef(repository, "\(remoteNamespace)HEAD")
    if let match,
       match.utf16.count > remoteNamespace.utf16.count,
       JSCompat.startsWith(match, remoteNamespace) {
        // strip out everything related to the remote because this
        // is likely to be a tracked branch locally
        // e.g. `main`, `develop`, etc
        return JSCompat.dropFirst(match, remoteNamespace.unicodeScalars.count)
    }

    return nil
}

/// `string.slice(0, -1)`: the string without its last UTF-16 code unit.
private func dropLastCodeUnit(_ string: String) -> String {
    String(decoding: string.utf16.dropLast(), as: UTF16.self)
}
