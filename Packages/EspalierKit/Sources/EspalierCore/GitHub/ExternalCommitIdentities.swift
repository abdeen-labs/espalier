// Ported from desktop #23250 (lib/external-authorship.ts and its part of
// app-store.ts): the accounts' commit identities for other git apps.
//
// With Each Account chosen and "Use in other Git apps" on, git outside
// Espalier (a terminal, an editor) committing in a repository assigned to
// an account gets that account's name and email as its defaults. Espalier
// keeps files of its own for it:
//
// - one identity file per account (`account-<sha256>.gitconfig`), its
//   `[user]` name and email, and
// - a routing file (`repositories.gitconfig`) of conditional includes: for
//   each assigned repository, its common git directory exactly and
//   `<common dir>/worktrees/*`, so its linked worktrees match and its
//   submodules (`<common dir>/modules/…`) and repositories nested in it
//   don't. Repositories without an account have no conditions.
//
// One plain `[include]` of the routing file goes at the end of the user's
// global configuration (`updateGlobalConfigInclude`), after what's there,
// so it overrides the global `user.name` and `user.email`; a repository's
// own configuration, `-c`, and the environment keep git's precedence.
// Espalier's own commits keep using the environment
// (`CommitIdentityOverride`) either way.
//
// The files live in Espalier's Application Support folder because Espalier
// owns it: nothing of the user's or another app's is there to collide
// with, turning the option off can delete them without asking whose they
// are, and nothing lands in the home folder or in a dotfiles repository the
// global configuration links into (the user's does). The include names the
// routing file by its absolute path, so it reads the same through a
// symlinked global configuration, and on another Mac that shares the
// configuration git ignores it, as it ignores any include whose file isn't
// there.
//
// Only turning the option on (or choosing Each Account with it on) adds
// the include. Syncs after that, as repositories, their accounts, and the
// identities change, rewrite Espalier's files and leave the global
// configuration alone, so an include the user removed by hand stays
// removed. Turning the option off, or choosing Git Config, removes the
// include first and then the files.

import CryptoKit
import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import Observation
import os

private let logger = Log.logger(category: "external-commit-identities")

/// What Espalier installed for other git apps, kept between launches
/// (`PreferenceKey.externalCommitIdentities`); nil when nothing is.
struct ExternalIdentityInstallation: Codable, Equatable, Sendable {
    /// The global configuration file the include is in, or goes in, as git
    /// names it (a symbolic link isn't resolved).
    var globalConfigPath: String
    /// The folder of Espalier's files.
    var directory: String
    /// Whether the next sync adds the include: the option was turned on and
    /// adding it hasn't succeeded yet, or the include was removed.
    var includePending: Bool
    /// Each routed repository's common git directory, as last found: a
    /// repository that can't be read now (missing, say) keeps its route.
    var routes: [Route]

    struct Route: Codable, Equatable, Sendable {
        /// The repository's path.
        var path: String
        /// The real path of its common git directory.
        var commonDirectory: String
    }

    /// The routing file, which the include names.
    var routingFile: String {
        POSIXPath.join(directory, ExternalCommitIdentities.routingFileName)
    }
}

/// The accounts' commit identities for git in other apps: the setting, and
/// keeping Espalier's files and the include in the global configuration in
/// step with it while Espalier runs.
@MainActor @Observable
public final class ExternalCommitIdentities {
    /// Whether other git apps get the accounts' identities. It takes effect
    /// while commits use each account's (`CommitIdentityMode.accounts`) and
    /// is remembered while they use git's configuration.
    public private(set) var isOn: Bool
    /// Why the last sync couldn't write or remove Espalier's files or the
    /// include; nil once one succeeds.
    public private(set) var problem: String?

    @ObservationIgnored weak var app: AppModel?
    @ObservationIgnored private let store: PreferenceStore
    /// The folder a new installation's files go in.
    @ObservationIgnored private let directory: String
    @ObservationIgnored private var installation: ExternalIdentityInstallation?
    /// Whether syncs run: from the end of the app's launch, once its
    /// repositories are loaded.
    @ObservationIgnored private var isStarted = false
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var needsSync = false
    /// Whether the next sync adds the include: the option took effect.
    @ObservationIgnored private var includeRequested = false
    /// Whether the option was in effect when last checked.
    @ObservationIgnored private var wasInEffect = false
    /// The contents of Espalier's files as this launch last wrote them, by
    /// name, so unchanged files aren't written again.
    @ObservationIgnored private var written: [String: Data] = [:]
    /// The common git directories found this launch, by repository path.
    @ObservationIgnored private var commonDirectories: [ExactString: String] = [:]

    nonisolated static let routingFileName = "repositories.gitconfig"

    init(store: PreferenceStore, directory: String) {
        self.store = store
        self.directory = directory
        isOn = store.getBoolean(PreferenceKey.commitIdentitiesInOtherApps, false)
        installation = store.getObject(PreferenceKey.externalCommitIdentities, as: ExternalIdentityInstallation.self)
    }

    /// Turns the option on or off. Turning it on, with commits using each
    /// account's identity, adds the include to the global configuration
    /// again even if it was removed by hand; turning it off removes the
    /// include and Espalier's files.
    public func setOn(_ on: Bool) {
        guard on != isOn else {
            return
        }
        logger.info("Other git apps \(on ? "use" : "don't use", privacy: .public) the accounts' identities")
        isOn = on
        store.setBoolean(PreferenceKey.commitIdentitiesInOtherApps, on)
        setNeedsSync()
    }

    /// Syncs again after a problem, adding the include if it's still to be
    /// added.
    public func retry() {
        setNeedsSync()
    }

    /// Starts syncing, at the end of the app's launch: the files are written
    /// once, and from then on whenever what they hold changes.
    func start() {
        guard !isStarted else {
            return
        }
        isStarted = true
        wasInEffect = isInEffect
        setNeedsSync()
    }

    /// Something the files depend on may have changed (the repositories,
    /// their accounts, the identities, the choice of where commits' identity
    /// comes from): a sync runs, writing only what changed.
    func setNeedsSync() {
        guard isStarted else {
            return
        }
        // Turning the option on, or choosing Each Account with it on, puts
        // the include back.
        let inEffect = isInEffect
        if inEffect, !wasInEffect {
            includeRequested = true
        }
        wasInEffect = inEffect
        // Nothing to write or remove, and no sync that may have written.
        guard inEffect || installation != nil || task != nil else {
            problem = nil
            return
        }
        needsSync = true
        guard task == nil else {
            return
        }
        task = Task { [weak self] in
            await self?.runSyncs()
        }
    }

    /// Whether no sync runs or is waiting.
    var isIdle: Bool {
        task == nil
    }

    /// Waits for the syncs asked for so far.
    func idle() async {
        while let task {
            await task.value
        }
    }

    private var isInEffect: Bool {
        isOn && app?.commitIdentities.mode == .accounts
    }

    private func runSyncs() async {
        while needsSync, let app {
            needsSync = false
            let addsInclude = includeRequested
            includeRequested = false
            let inEffect = isInEffect
            do {
                try await app.environment.withRuntimes {
                    if inEffect {
                        try await self.install(in: app, addingInclude: addsInclude)
                    } else {
                        try await self.uninstall()
                    }
                }
                problem = nil
            } catch {
                logger.error("Couldn't update the identities for other git apps: \(error.localizedDescription, privacy: .public)")
                problem = (error as? GitLibError)?.message
                    ?? "Couldn't update the identities other Git apps use. \(error.localizedDescription)"
            }
        }
        task = nil
    }

    private func save(_ installation: ExternalIdentityInstallation?) {
        guard installation != self.installation else {
            return
        }
        self.installation = installation
        store.setObject(PreferenceKey.externalCommitIdentities, installation)
    }

    // MARK: Installing

    /// Writes the identity files and the routing file, and adds the include
    /// when it's to be added. The installation is saved before the include
    /// is written, so it can be removed after a failure or a relaunch.
    private func install(in app: AppModel, addingInclude: Bool) async throws {
        var installation: ExternalIdentityInstallation
        if let existing = self.installation {
            installation = existing
        } else {
            let globalConfigPath = try await getGlobalConfigFile()
            installation = ExternalIdentityInstallation(globalConfigPath: globalConfigPath, directory: directory, includePending: true, routes: [])
            written = [:]
        }
        if addingInclude {
            installation.includePending = true
        }
        save(installation)

        // Each account with a name and email git takes has a file; a
        // repository whose account has none gets no route, and other apps
        // use git's configuration there.
        var files: [String: Data] = [:]
        var fileNames: [AccountIdentity: String] = [:]
        for identity in app.commitIdentities.settings.identities where identity.problem == nil {
            let name = Self.identityFileName(identity.account)
            files[name] = Data(try Self.identityFile(identity).utf8)
            fileNames[identity.account] = name
        }

        let records = app.repositories
        let saved = Dictionary(installation.routes.map { (ExactString($0.path), $0.commonDirectory) }, uniquingKeysWith: { _, last in last })
        var routing = Self.header
        var routes: [ExternalIdentityInstallation.Route] = []
        for record in records {
            guard let account = record.accountIdentity, let fileName = fileNames[account] else {
                continue
            }
            let path = ExactString(record.path)
            var commonDirectory = commonDirectories[path]
            if commonDirectory == nil, !record.isMissing {
                commonDirectory = await findCommonGitDirectory(record.path)
                commonDirectories[path] = commonDirectory
            }
            guard let commonDirectory = commonDirectory ?? saved[path] else {
                continue
            }
            do {
                routing += try Self.routingSections(commonDirectory: commonDirectory, identityFile: fileName)
            } catch {
                logger.error("A repository's git directory can't be routed: \(error.localizedDescription, privacy: .public)")
                continue
            }
            routes.append(ExternalIdentityInstallation.Route(path: record.path, commonDirectory: commonDirectory))
        }
        files[Self.routingFileName] = Data(routing.utf8)

        let previous = written
        written = [:]
        try await writeExternalIdentityFiles(files, in: installation.directory, previous: previous)
        written = files
        installation.routes = routes
        save(installation)

        if installation.includePending {
            try await updateGlobalConfigInclude(installation.routingFile, in: installation.globalConfigPath, .add)
            installation.includePending = false
            save(installation)
        }
    }

    // MARK: Removing

    /// Removes the include, then Espalier's files.
    private func uninstall() async throws {
        guard var installation else {
            return
        }
        written = [:]
        try await updateGlobalConfigInclude(installation.routingFile, in: installation.globalConfigPath, .remove)
        installation.includePending = true
        save(installation)
        try await removeExternalIdentityFiles(in: installation.directory)
        save(nil)
    }

    // MARK: The files

    private static let header = "# Espalier writes this file for Settings \u{25B8} Git \u{25B8} Use in other Git apps.\n"

    /// The name of `account`'s identity file.
    static func identityFileName(_ account: AccountIdentity) -> String {
        let digest = SHA256.hash(data: Data(account.key.utf8))
        return "account-\(digest.map { String(format: "%02x", $0) }.joined()).gitconfig"
    }

    private static func identityFile(_ identity: AccountCommitIdentity) throws -> String {
        "\(header)[user]\n\tname = \(try quotedConfigValue(identity.name))\n\temail = \(try quotedConfigValue(identity.email))\n"
    }

    /// The conditions that include `identityFile` in the repository whose
    /// common git directory is `commonDirectory`: the directory exactly (the
    /// main worktree) and `<common dir>/worktrees/*` (each linked one).
    /// Nothing under it matches otherwise, so its submodules and the
    /// repositories nested in it don't. The file's name is relative to the
    /// routing file's folder.
    ///
    /// - Throws: When the directory's path holds a line break.
    static func routingSections(commonDirectory: String, identityFile: String) throws -> String {
        let pattern = literalWildmatchPattern(commonDirectory)
        let path = try quotedConfigValue(identityFile)
        return try [pattern, "\(pattern)/worktrees/*"].map { pattern in
            "[includeIf \(try quotedConfigSubsection("gitdir:\(pattern)"))]\n\tpath = \(path)\n"
        }.joined()
    }
}

/// The real path of the common git directory of the worktree whose top
/// level is `path`; nil when there's none: no repository there, one found
/// above it instead (the folder is inside another repository's worktree),
/// or a path git can't report on lines of their own.
///
/// It's the real path because `gitdir:` conditions match the real path of
/// the git directory first.
@concurrent
private func findCommonGitDirectory(_ path: String) async -> String? {
    guard !path.unicodeScalars.contains(where: { $0 == "\n" || $0 == "\r" }),
          let result = try? await git(
              ["rev-parse", "--path-format=absolute", "--git-common-dir", "--show-cdup"],
              path,
              "findCommonGitDirectory",
              options: GitExecutionOptions(successExitCodes: [0, 128])
          ),
          result.exitCode == 0
    else {
        return nil
    }
    let lines = JSCompat.split(result.stdout, "\n")
    guard lines.count == 3, lines[1].isEmpty, lines[2].isEmpty, POSIXPath.isAbsolute(lines[0]) else {
        return nil
    }
    return realPath(lines[0])
}

/// Writes each of `files` into `directory` (made when missing) whose
/// contents differ from `previous`'s, each replaced in one step, and
/// removes the identity files that aren't among them.
@concurrent
private func writeExternalIdentityFiles(_ files: [String: Data], in directory: String, previous: [String: Data]) async throws {
    try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
    for (name, contents) in files where previous[name] != contents {
        try contents.write(to: URL(exactFilePath: POSIXPath.join(directory, name)), options: .atomic)
    }
    for name in try FileManager.default.contentsOfDirectory(atPath: directory)
        where isExternalIdentityFile(name) && name != ExternalCommitIdentities.routingFileName && files[name] == nil {
        try FileManager.default.removeItem(atPath: POSIXPath.join(directory, name))
    }
}

/// Removes Espalier's files from `directory`, and the folder once nothing
/// else is in it.
@concurrent
private func removeExternalIdentityFiles(in directory: String) async throws {
    let names: [String]
    do {
        names = try FileManager.default.contentsOfDirectory(atPath: directory)
    } catch CocoaError.fileReadNoSuchFile {
        return
    }
    for name in names where isExternalIdentityFile(name) {
        try FileManager.default.removeItem(atPath: POSIXPath.join(directory, name))
    }
    // Something else put there stays, and so does the folder.
    _ = rmdir(directory)
}

/// Whether `name` is one of Espalier's files: the routing file or an
/// account's identity file.
private func isExternalIdentityFile(_ name: String) -> Bool {
    if JSCompat.strictEquals(name, ExternalCommitIdentities.routingFileName) {
        return true
    }
    let hex = name.utf8.dropFirst("account-".utf8.count).dropLast(".gitconfig".utf8.count)
    return JSCompat.startsWith(name, "account-") && JSCompat.endsWith(name, ".gitconfig")
        && hex.count == 64 && hex.allSatisfy { (UInt8(ascii: "0")...UInt8(ascii: "9")).contains($0) || (UInt8(ascii: "a")...UInt8(ascii: "f")).contains($0) }
}
