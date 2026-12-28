// The SSH key a repository's remotes use: `core.sshCommand` in the
// repository's own git configuration, so git in Terminal and other git apps
// use the key too.

import EspalierSupport
import Foundation
import GitHubKit
import GitKit

/// The SSH key a repository's own configuration chooses.
public enum RepositorySSHKey: Sendable, Equatable {
    /// None: ssh's own choice, from its configuration, agent, and default
    /// keys.
    case standard
    /// The key file at this path.
    case key(String)
    /// An ssh command Espalier didn't write.
    case command(String)

    private static let prefix = "ssh -i "
    private static let suffix = " -o IdentitiesOnly=yes"

    /// Reads `core.sshCommand`.
    public init(command: String?) {
        guard let command, !command.isEmpty else {
            self = .standard
            return
        }
        if let path = Self.keyPath(in: command) {
            self = .key(path)
        } else {
            self = .command(command)
        }
    }

    /// The `core.sshCommand` that uses the key at `path` and offers the
    /// server no other: a server such as GitHub takes the first key it
    /// knows, which may be another account's.
    static func command(forKeyAt path: String) -> String {
        prefix + posixShellQuote(path) + suffix
    }

    /// The key's path in a command `command(forKeyAt:)` wrote; nil for any
    /// other command.
    private static func keyPath(in command: String) -> String? {
        let bytes = Array(command.utf8)
        let start = prefix.utf8.count + 1
        let end = bytes.count - suffix.utf8.count - 1
        guard start < end else {
            return nil
        }
        // What's between the outer quotes, each `'\''` a quote.
        var path: [UInt8] = []
        var index = start
        while index < end {
            path.append(bytes[index])
            index += bytes[index] == UInt8(ascii: "'") ? 4 : 1
        }
        let result = String(decoding: path, as: UTF8.self)
        return JSCompat.strictEquals(self.command(forKeyAt: result), command) ? result : nil
    }
}

/// Whether git reaches `url` over SSH: `ssh://…`, or `[user@]host:path`.
public func isSSHRemoteURL(_ url: String) -> Bool {
    let scheme = url.prefix(12).lowercased()
    if scheme.hasPrefix("ssh://") || scheme.hasPrefix("git+ssh://") || scheme.hasPrefix("ssh+git://") {
        return true
    }
    guard !url.contains("://"), let colon = url.firstIndex(of: ":"), colon != url.startIndex else {
        return false
    }
    // With a slash before the colon it's a path.
    return !url[..<colon].contains("/")
}

extension RepositoryModel {
    /// The SSH key the repository's own configuration chooses.
    ///
    /// - Throws: Git's error when the configuration can't be read.
    public func loadSSHKey() async throws(OperationError) -> RepositorySSHKey {
        let repository = gitRepository
        do {
            return try await environment.withRuntimes {
                RepositorySSHKey(command: try await getConfigValue(repository, "core.sshCommand", onlyLocal: true))
            }
        } catch {
            throw await ErrorClassifier.classify(
                error,
                descriptor: OperationDescriptor(kind: .setRepositoryGitConfig, lanes: []),
                record: record,
                context: ClassificationContext()
            )
        }
    }

    /// Makes the repository's SSH remotes use the key at `path` (a leading
    /// `~` is the home folder), or with an empty path, ssh's own choice,
    /// given what `loadSSHKey()` loaded. A command Espalier didn't write
    /// stays until a key replaces it. Nothing is written when nothing
    /// changed.
    ///
    /// Holds the network lane: network operations read the command.
    ///
    /// - Throws: `.precondition` for a key that isn't there, or whose path
    ///   ssh would read as another; git's error when the configuration can't
    ///   be written; `busy` while another operation runs here.
    public func saveSSHKey(_ path: String, loaded: RepositorySSHKey) async throws(OperationError) {
        let path = expandingTilde(JSCompat.trim(path), home: environment.homeDirectory)
        let command: String?
        if path.isEmpty {
            guard case .key = loaded else {
                return
            }
            command = nil
        } else {
            if case .key(let current) = loaded, JSCompat.strictEquals(current, path) {
                return
            }
            if let problem = sshKeyProblem(path) {
                throw OperationError(.precondition(problem), operation: .setRepositoryGitConfig, repositoryID: id)
            }
            command = RepositorySSHKey.command(forKeyAt: path)
        }
        let descriptor = OperationDescriptor(kind: .setRepositoryGitConfig, lanes: [.network], refreshAfter: .metadata)
        try await perform(descriptor) { ctx in
            if let command {
                try await setConfigValue(ctx.repository, "core.sshCommand", command)
            } else {
                try await removeConfigValue(ctx.repository, "core.sshCommand")
            }
        }
    }

    /// Why ssh couldn't use the key at `path`, if it couldn't.
    private func sshKeyProblem(_ path: String) -> String? {
        guard POSIXPath.isAbsolute(path) else {
            return "Enter the SSH key's full path."
        }
        // ssh replaces these in a key's path (ssh_config's TOKENS).
        guard !path.contains("%"), !path.contains("${") else {
            return "SSH can't use a key whose path contains % or ${."
        }
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: path, isDirectory: &isDirectory), !isDirectory.boolValue else {
            return "There's no SSH key at \(path)."
        }
        return nil
    }
}
