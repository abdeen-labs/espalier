// The SSH key of a repository, against real repositories: what git hands
// ssh, a scripted one on the PATH, which records its arguments.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@Suite("Repository SSH key", .offline, .hangGuard(minutes: 5)) @MainActor
struct RepositorySSHKeyTests {
    /// A key file named `name` in a folder of its own.
    private func makeKey(_ name: String) throws -> String {
        let path = POSIXPath.join(try createTempDirectory(), name)
        try Data("key".utf8).write(to: URL(exactFilePath: path))
        return path
    }

    @Test("git gives ssh the key chosen, whatever its path, and only it", arguments: ["id_work", "my key", "joe's key", "'", "$(touch x) `y` \\ \"z\"", "cle\u{301}"])
    func gitUsesKey(_ name: String) async throws {
        let local = try await setupTwoCommitRepo()
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        let model = try await harness.addAndSelect(local, to: app)
        let key = try makeKey(name)

        try await model.saveSSHKey(key, loaded: try await model.loadSSHKey())

        #expect(try await model.loadSSHKey() == .key(key))
        let bin = try createTempDirectory()
        let log = POSIXPath.join(bin, "arguments")
        try writeScript(POSIXPath.join(bin, "ssh"), "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$SSH_LOG\"\nexit 1\n")
        _ = try? await git(["ls-remote", "git@example.com:joe/app.git"], local.path, "test", options: GitExecutionOptions(env: [
            "PATH": "\(bin):/usr/bin:/bin", "SSH_LOG": log,
        ]))
        let arguments = try String(contentsOf: URL(filePath: log), encoding: .utf8)
        #expect(arguments.hasPrefix("-i\n\(key)\n-o\nIdentitiesOnly=yes\n"))
        await app.idle()
    }

    @Test("an empty path goes back to ssh's own choice")
    func clears() async throws {
        let local = try await setupTwoCommitRepo()
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        let model = try await harness.addAndSelect(local, to: app)
        #expect(try await model.loadSSHKey() == .standard)
        try await model.saveSSHKey("", loaded: .standard)

        let key = try makeKey("id")
        try await model.saveSSHKey(key, loaded: .standard)
        try await model.saveSSHKey(" ", loaded: .key(key))

        #expect(try await getConfigValue(local, "core.sshCommand", onlyLocal: true) == nil)
        await app.idle()
    }

    @Test("a command Espalier didn't write stays until a key replaces it")
    func otherCommand() async throws {
        let local = try await setupTwoCommitRepo()
        let command = "ssh -i ~/.ssh/id -o IdentitiesOnly=yes"
        try await runGit(["config", "core.sshCommand", command], local)
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        let model = try await harness.addAndSelect(local, to: app)

        let loaded = try await model.loadSSHKey()
        #expect(loaded == .command(command))
        try await model.saveSSHKey("", loaded: loaded)
        #expect(try await getConfigValue(local, "core.sshCommand", onlyLocal: true) == command)

        let key = try makeKey("id")
        try await model.saveSSHKey(key, loaded: loaded)
        #expect(try await model.loadSSHKey() == .key(key))
        await app.idle()
    }

    @Test("refuses a key ssh couldn't use, and writes nothing", arguments: ["/nonexistent/id", "id", "/", "/tmp/%h", "/tmp/${HOME}"])
    func refuses(_ path: String) async throws {
        let local = try await setupTwoCommitRepo()
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        let model = try await harness.addAndSelect(local, to: app)

        await #expect(throws: OperationError.self) {
            try await model.saveSSHKey(path, loaded: .standard)
        }
        #expect(try await getConfigValue(local, "core.sshCommand", onlyLocal: true) == nil)
        await app.idle()
    }

    @Test("tells SSH remotes from HTTPS ones and paths", arguments: [
        NamedCase("scp-like", (url: "git@github.com:joe/app.git", isSSH: true)),
        NamedCase("scp-like without a user", (url: "work:joe/app.git", isSSH: true)),
        NamedCase("ssh", (url: "SSH://git@example.com:22/joe/app.git", isSSH: true)),
        NamedCase("https with a port", (url: "https://example.com:8443/joe/app.git", isSSH: false)),
        NamedCase("path", (url: "/srv/git/a:b.git", isSSH: false)),
        NamedCase("relative path", (url: "../app.git", isSSH: false)),
    ])
    func sshURLs(_ testCase: NamedCase<(url: String, isSSH: Bool)>) {
        #expect(isSSHRemoteURL(testCase.value.url) == testCase.value.isSSH)
    }
}
