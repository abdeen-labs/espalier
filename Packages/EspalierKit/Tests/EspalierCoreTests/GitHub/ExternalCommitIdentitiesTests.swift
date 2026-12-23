// Ported from desktop #23250's external-authorship-test.ts and
// app-store-accounts-test.ts, where they check behavior.
//
// The accounts' identities in other git apps, against real git and an
// isolated global configuration: what `git config user.name` answers
// outside Espalier in assigned and unassigned repositories, their linked
// worktrees and submodules, and paths git could read as patterns; turning
// the option on and off, and choosing Git Config; keeping in step as
// repositories and identities change; and the global configuration where
// git writes it, kept byte for byte.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import Testing
import TestSupport

@Suite("External commit identities", .offline, .hangGuard(minutes: 5)) @MainActor
struct ExternalCommitIdentitiesTests {
    let first = dotComAccount(login: "first", id: 11, token: "gho_first")
    let second = dotComAccount(login: "second", id: 12, token: "gho_second")

    /// The global configuration the tests start with: a name and email of
    /// its own.
    private let globalUser = "# Mine\n[user]\n\tname = Global Name\n\temail = global@example.com\n"

    /// A loaded app with `first` and `second` signed in, named "First
    /// Person" and "Second Person", committing as each account. A
    /// repository whose origin is octocat/hello is assigned `first` when
    /// it's added, and one whose origin is octocat/world `second`.
    private func app(_ harness: AppHarness) async throws -> AppModel {
        try await harness.store(first, second)
        harness.mockUsers([first, second])
        for (name, account) in [("hello", first), ("world", second)] {
            harness.gitHub.on("GET", "/repos/octocat/\(name)") { request in
                guard request.header("Authorization") == "Bearer \(account.token)" else {
                    return .json(["message": "Not Found"], status: 404)
                }
                return .json(encoding: apiFullRepository(name: name))
            }
        }
        let app = await harness.loadedAppWithAccounts()
        #expect(app.commitIdentities.update(first.identity, name: "First Person", email: "first@example.com"))
        #expect(app.commitIdentities.update(second.identity, name: "Second Person", email: "second@example.com"))
        app.commitIdentities.setMode(.accounts)
        await app.idle()
        return app
    }

    /// A new repository at `name` in `parent` (a new folder by default),
    /// whose origin is octocat's repository `origin` (none when nil).
    private func repository(_ name: String = "repository", in parent: String? = nil, origin: String? = "hello") async throws -> Repository {
        let path = POSIXPath.join(try parent ?? createTempDirectory(), name)
        try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: true)
        let repository = Repository(path: path)
        _ = try await runGit(["init", "--quiet", "--initial-branch=master"], repository)
        if let origin {
            _ = try await runGit(["remote", "add", "origin", "https://github.com/octocat/\(origin).git"], repository)
        }
        return repository
    }

    @discardableResult
    private func add(_ repository: Repository, to app: AppModel) async throws -> RepositoryID {
        let id = try #require(try await app.addRepositories([repository.path]).added.first)
        await app.idle()
        return id
    }

    /// What git outside Espalier reads for `key` at `path`, with every
    /// include; nil when it's unset.
    private func configured(_ key: String, at path: String) async throws -> String? {
        let result = try await Dugite.exec(["config", key], path)
        return result.exitCode == 0 ? JSCompat.trim(String(decoding: result.stdout, as: UTF8.self)) : nil
    }

    private func name(at repository: Repository) async throws -> String? {
        try await configured("user.name", at: repository.path)
    }

    private func bytes(_ path: String) throws -> Data {
        try Data(contentsOf: URL(exactFilePath: path))
    }

    /// Espalier's folder of files for other apps.
    private func filesFolder(_ harness: AppHarness) -> String {
        harness.environment.directories.externalCommitIdentities.path(percentEncoded: false)
    }

    private func routingFile(_ harness: AppHarness) -> String {
        POSIXPath.join(filesFolder(harness), ExternalCommitIdentities.routingFileName)
    }

    private func includePaths(in configPath: String) async throws -> [String] {
        let result = try await Dugite.exec(["config", "--file", configPath, "--get-all", "include.path"], POSIXPath.dirname(configPath))
        return JSCompat.split(String(decoding: result.stdout, as: UTF8.self), "\n").filter { !$0.isEmpty }
    }

    // MARK: Where it applies

    @Test("git in other apps commits with a repository's account, in its linked worktrees too, and not in an unassigned repository or a submodule")
    func appliesToAssignedRepositories() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let firsts = try await repository()
            let seconds = try await repository(origin: "world")
            let unassigned = try await repository(origin: nil)
            let firstsID = try await add(firsts, to: app)
            try await add(seconds, to: app)
            try await add(unassigned, to: app)
            #expect(app.record(firstsID)?.accountLogin == "first")

            // A commit, a linked worktree, and a submodule in the first's.
            _ = try await runGit(["commit", "--allow-empty", "-m", "Initial"], unassigned)
            _ = try await runGit(["commit", "--allow-empty", "-m", "Initial"], firsts)
            _ = try await runGit(["-c", "protocol.file.allow=always", "submodule", "add", unassigned.path, "lib"], firsts)
            _ = try await runGit(["commit", "-m", "Add lib"], firsts)
            let worktree = Repository(path: POSIXPath.join(try createTempDirectory(), "linked"))
            _ = try await runGit(["worktree", "add", "-b", "linked", worktree.path], firsts)
            let submodule = Repository(path: POSIXPath.join(firsts.path, "lib"))

            // Off by default: git's configuration everywhere.
            #expect(app.externalCommitIdentities.isOn == false)
            #expect(try await name(at: firsts) == "Global Name")

            app.externalCommitIdentities.setOn(true)
            await app.idle()

            #expect(app.externalCommitIdentities.problem == nil)
            #expect(try await name(at: firsts) == "First Person")
            #expect(try await configured("user.email", at: firsts.path) == "first@example.com")
            #expect(try await name(at: worktree) == "First Person")
            #expect(try await name(at: seconds) == "Second Person")
            #expect(try await configured("user.email", at: seconds.path) == "second@example.com")
            #expect(try await name(at: unassigned) == "Global Name")
            #expect(try await name(at: submodule) == "Global Name")
            // A worktree added later matches too.
            let later = Repository(path: POSIXPath.join(try createTempDirectory(), "later"))
            _ = try await runGit(["worktree", "add", "-b", "later", later.path], firsts)
            #expect(try await name(at: later) == "First Person")

            // A commit made outside Espalier, without the test's identity.
            try await withGitEnvironment([
                "GIT_AUTHOR_NAME": nil, "GIT_AUTHOR_EMAIL": nil, "GIT_COMMITTER_NAME": nil, "GIT_COMMITTER_EMAIL": nil,
            ]) {
                _ = try await runGit(["commit", "--allow-empty", "-m", "From a terminal"], seconds)
                #expect(try await runGit(["log", "-1", "--format=%an <%ae>|%cn <%ce>"], seconds)
                    == "Second Person <second@example.com>|Second Person <second@example.com>\n")
            }

            // The repository's own configuration comes first, for other
            // apps; Espalier's commits keep the account's identity.
            _ = try await runGit(["config", "--local", "user.name", "Local Name"], firsts)
            #expect(try await name(at: firsts) == "Local Name")
            let model = try #require(app.repository(firstsID))
            try harness.write("a.txt", "a\n", in: firsts)
            await model.refresh(.status, reason: .user)
            _ = try await model.commit.commit()
            #expect(try await runGit(["log", "-1", "--format=%an <%ae>"], firsts) == "First Person <first@example.com>\n")
            await settle(app, harness)
        }
    }

    /// A repository's folder name, and a neighbor's its conditions would
    /// match if git read them as patterns, or if their quoting were off.
    nonisolated static let patternNames: [NamedCase<(name: String, neighbor: String)>] =
        PatternPath.all.map { NamedCase($0.testDescription, ($0.name, $0.decoy)) } + [
            NamedCase("a quote", ("quote\"d", "quoted")),
            NamedCase("a backslash", ("back\\slash", "backslash")),
            NamedCase("a tab", ("tab\there", "tabthere")),
        ]

    @Test("a repository whose path has glob characters, quotes, backslashes, or tabs gets its account, and its neighbor doesn't", arguments: patternNames)
    func matchesLiteralPaths(_ testCase: NamedCase<(name: String, neighbor: String)>) async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let parent = try createTempDirectory()
            let assigned = try await repository(testCase.value.name, in: parent)
            let neighbor = try await repository(testCase.value.neighbor, in: parent, origin: nil)
            try await add(assigned, to: app)
            try await add(neighbor, to: app)

            app.externalCommitIdentities.setOn(true)
            await app.idle()

            #expect(app.externalCommitIdentities.problem == nil)
            #expect(try await name(at: assigned) == "First Person")
            #expect(try await name(at: neighbor) == "Global Name")
            await settle(app, harness)
        }
    }

    // MARK: Turning it on and off

    @Test("turning the option off, or choosing Git Config, removes the include and then Espalier's files, leaving the global config as it was")
    func turnsOff() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness(checksGitLFS: true)
            let app = try await app(harness)
            let local = try await repository()
            try await add(local, to: app)
            // As the launch left it (with git LFS's filters).
            let original = try bytes(configPath)

            app.externalCommitIdentities.setOn(true)
            await app.idle()
            #expect(try await includePaths(in: configPath) == [routingFile(harness)])
            #expect(FileManager.default.fileExists(atPath: routingFile(harness)))
            #expect(try await name(at: local) == "First Person")

            app.externalCommitIdentities.setOn(false)
            await app.idle()
            #expect(try bytes(configPath) == original)
            #expect(!FileManager.default.fileExists(atPath: filesFolder(harness)))
            #expect(try await name(at: local) == "Global Name")

            // Git Config suspends it, and remembers it's on.
            app.externalCommitIdentities.setOn(true)
            await app.idle()
            #expect(try await name(at: local) == "First Person")
            app.commitIdentities.setMode(.git)
            await app.idle()
            #expect(app.externalCommitIdentities.isOn)
            #expect(try bytes(configPath) == original)
            #expect(!FileManager.default.fileExists(atPath: filesFolder(harness)))
            #expect(try await name(at: local) == "Global Name")

            // It's remembered across launches too.
            let relaunched = await harness.loadedAppWithAccounts()
            #expect(relaunched.externalCommitIdentities.isOn)
            await relaunched.idle()
            #expect(try bytes(configPath) == original)

            relaunched.commitIdentities.setMode(.accounts)
            await relaunched.idle()
            #expect(try await name(at: local) == "First Person")
            await settle(app, harness)
            await settle(relaunched, harness)
        }
    }

    @Test("syncs don't put back an include the user removed; turning the option on does")
    func keepsUserRemoval() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let local = try await repository()
            let id = try await add(local, to: app)
            app.externalCommitIdentities.setOn(true)
            await app.idle()

            let removal = try await Dugite.exec(
                ["config", "--global", "--fixed-value", "--unset-all", "include.path", routingFile(harness)],
                local.path
            )
            try #require(removal.exitCode == 0)
            let removed = try bytes(configPath)

            // The repository's account and its identity change; so does a
            // launch.
            try await app.updateRepositoryAccount(id, login: "second")
            #expect(app.commitIdentities.update(second.identity, name: "Second Renamed"))
            await app.idle()
            let relaunched = await harness.loadedAppWithAccounts()
            await relaunched.idle()
            #expect(try bytes(configPath) == removed)
            #expect(try await name(at: local) == "Global Name")

            relaunched.externalCommitIdentities.setOn(false)
            relaunched.externalCommitIdentities.setOn(true)
            await relaunched.idle()
            #expect(try await includePaths(in: configPath) == [routingFile(harness)])
            #expect(try await name(at: local) == "Second Renamed")
            await settle(app, harness)
            await settle(relaunched, harness)
        }
    }

    // MARK: Keeping in step

    @Test("follows identity edits, assignments, and repositories added, removed, and moved")
    func keepsInStep() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let local = try await repository()
            let id = try await add(local, to: app)
            app.externalCommitIdentities.setOn(true)
            await app.idle()
            #expect(try await name(at: local) == "First Person")

            #expect(app.commitIdentities.update(first.identity, name: "First Renamed", email: "renamed@example.com"))
            await app.idle()
            #expect(try await name(at: local) == "First Renamed")
            #expect(try await configured("user.email", at: local.path) == "renamed@example.com")

            try await app.updateRepositoryAccount(id, login: "second")
            await app.idle()
            #expect(try await name(at: local) == "Second Person")

            try await app.updateRepositoryAccount(id, login: nil)
            await app.idle()
            #expect(try await name(at: local) == "Global Name")

            try await app.updateRepositoryAccount(id, login: "first")
            let added = try await repository()
            let addedID = try await add(added, to: app)
            #expect(try await name(at: added) == "First Renamed")
            try await app.removeRepository(addedID, moveToTrash: false, confirmed: [.removeRepository])
            await app.idle()
            #expect(try await name(at: added) == "Global Name")

            let moved = POSIXPath.join(try createTempDirectory(), "moved")
            try FileManager.default.moveItem(atPath: local.path, toPath: moved)
            try await app.relocateRepository(id, to: moved)
            await app.idle()
            #expect(try await configured("user.name", at: moved) == "First Renamed")
            #expect(app.externalCommitIdentities.problem == nil)
            await settle(app, harness)
        }
    }

    @Test("a repository that's missing at launch keeps its route")
    func keepsMissingRoute() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let local = try await repository()
            try await add(local, to: app)
            app.externalCommitIdentities.setOn(true)
            await app.idle()
            await settle(app, harness)

            let away = POSIXPath.join(try createTempDirectory(), "away")
            try FileManager.default.moveItem(atPath: local.path, toPath: away)
            let relaunched = await harness.loadedAppWithAccounts()
            // An identity edit rewrites the files while it's away.
            #expect(relaunched.commitIdentities.update(first.identity, name: "First Renamed"))
            await relaunched.idle()
            try FileManager.default.moveItem(atPath: away, toPath: local.path)

            #expect(try await name(at: local) == "First Renamed")
            await settle(relaunched, harness)
        }
    }

    @Test("a lock on the global config is a problem until it's gone and the user tries again")
    func reportsProblems() async throws {
        try await withIsolatedGitConfig { configPath in
            try Data(globalUser.utf8).write(to: URL(exactFilePath: configPath))
            let harness = try AppHarness()
            let app = try await app(harness)
            let local = try await repository()
            try await add(local, to: app)
            let original = try bytes(configPath)
            try Data("another process".utf8).write(to: URL(exactFilePath: configPath + ".lock"))

            app.externalCommitIdentities.setOn(true)
            await app.idle()
            #expect(app.externalCommitIdentities.problem != nil)
            #expect(try bytes(configPath) == original)
            #expect(try bytes(configPath + ".lock") == Data("another process".utf8))

            // A sync for another reason adds it once the lock is gone.
            try FileManager.default.removeItem(atPath: configPath + ".lock")
            app.externalCommitIdentities.retry()
            await app.idle()
            #expect(app.externalCommitIdentities.problem == nil)
            #expect(try await name(at: local) == "First Person")
            await settle(app, harness)
        }
    }

    // MARK: Where the global config is

    /// Where the global configuration is, as git finds it with `HOME` and
    /// no `GIT_CONFIG_GLOBAL`.
    nonisolated static let locations: [NamedCase<String>] = [
        NamedCase("only the XDG file", "xdg"),
        NamedCase("none yet", "missing"),
        NamedCase("~/.gitconfig, a symbolic link into a dotfiles folder", "symlink"),
    ]

    @Test("writes the global config git config --global writes, and leaves it as it was when turned off", arguments: locations)
    func writesGlobalConfig(_ testCase: NamedCase<String>) async throws {
        let home = try createTempDirectory()
        let gitconfig = POSIXPath.join(home, ".gitconfig")
        let written: String
        switch testCase.value {
        case "xdg":
            written = POSIXPath.join(home, ".config/git/config")
        case "symlink":
            written = POSIXPath.join(home, "dotfiles/gitconfig")
            try FileManager.default.createDirectory(atPath: POSIXPath.dirname(written), withIntermediateDirectories: true)
            try FileManager.default.createSymbolicLink(atPath: gitconfig, withDestinationPath: "dotfiles/gitconfig")
        default:
            written = gitconfig
        }
        if testCase.value != "missing" {
            try FileManager.default.createDirectory(atPath: POSIXPath.dirname(written), withIntermediateDirectories: true)
            try Data(globalUser.utf8).write(to: URL(exactFilePath: written))
        }
        let environment: [String: String?] = ["HOME": home, "XDG_CONFIG_HOME": nil, "GIT_CONFIG_GLOBAL": nil, "GIT_CONFIG_NOSYSTEM": "1"]
        try await withGitEnvironment(environment) {
            let harness = try AppHarness(checksGitLFS: true)
            let app = try await app(harness)
            let local = try await repository()
            let unassigned = try await repository(origin: nil)
            try await add(local, to: app)
            try await add(unassigned, to: app)
            // The launch writes git LFS's filters to the global config; with
            // none, there's none again.
            if testCase.value == "missing" {
                try FileManager.default.removeItem(atPath: written)
            }
            let original = FileManager.default.fileExists(atPath: written) ? try bytes(written) : Data()

            app.externalCommitIdentities.setOn(true)
            await app.idle()
            #expect(app.externalCommitIdentities.problem == nil)
            #expect(try await includePaths(in: written) == [routingFile(harness)])
            #expect(try await name(at: local) == "First Person")
            #expect(try await name(at: unassigned) == (testCase.value == "missing" ? nil : "Global Name"))
            switch testCase.value {
            case "xdg":
                #expect(!FileManager.default.fileExists(atPath: gitconfig))
            case "symlink":
                #expect(try FileManager.default.destinationOfSymbolicLink(atPath: gitconfig) == "dotfiles/gitconfig")
            default:
                break
            }

            app.externalCommitIdentities.setOn(false)
            await app.idle()
            #expect(try bytes(written) == original)
            #expect(try await name(at: local) == (testCase.value == "missing" ? nil : "Global Name"))
            if testCase.value == "symlink" {
                #expect(try FileManager.default.destinationOfSymbolicLink(atPath: gitconfig) == "dotfiles/gitconfig")
            }
            await settle(app, harness)
        }
    }
}
