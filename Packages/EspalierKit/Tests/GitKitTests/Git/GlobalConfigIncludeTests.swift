// Ported from desktop #23250's external-authorship-test.ts, its tests of
// the global configuration's include.
//
// Adding and removing an include in a global configuration with real git:
// which file `git config --global` writes, what git reads afterward, and
// that the rest of the file keeps every byte, its permissions, its lock,
// and its symbolic link.

import Darwin
import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@Suite("Global config include")
struct GlobalConfigIncludeTests {
    /// A home folder with an included file that sets `user.name` and
    /// `user.email`, in a folder whose name has a space, quotes, a
    /// backslash, and a tab.
    private struct Home {
        let path: String
        let include: String

        init() throws {
            path = try createTempDirectory()
            let folder = POSIXPath.join(path, "Espalier \"files\" \\ \tand more")
            try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
            include = POSIXPath.join(folder, "identities.gitconfig")
            try Data("[user]\n\tname = Included\n\temail = included@example.com\n".utf8).write(to: URL(exactFilePath: include))
        }

        var gitconfig: String {
            POSIXPath.join(path, ".gitconfig")
        }

        var xdgConfig: String {
            POSIXPath.join(path, ".config/git/config")
        }

        /// Git's environment with this home and no `GIT_CONFIG_GLOBAL`, or
        /// `global` as it.
        func environment(global: String? = nil) -> [String: String?] {
            [
                "HOME": path,
                "XDG_CONFIG_HOME": nil,
                "GIT_CONFIG_GLOBAL": global,
                "GIT_CONFIG_NOSYSTEM": "1",
            ]
        }
    }

    /// The configuration's `key`, as git reads it with every include,
    /// outside any repository; nil when it's unset.
    private func configValue(_ key: String, home: Home) async throws -> String? {
        let result = try await Dugite.exec(["config", key], home.path)
        return result.exitCode == 0 ? JSCompat.trim(String(decoding: result.stdout, as: UTF8.self)) : nil
    }

    private func bytes(_ path: String) throws -> Data {
        try Data(contentsOf: URL(exactFilePath: path))
    }

    private func write(_ contents: String, to path: String) throws {
        try FileManager.default.createDirectory(atPath: POSIXPath.dirname(path), withIntermediateDirectories: true)
        try Data(contents.utf8).write(to: URL(exactFilePath: path))
    }

    /// The include's section, as it's added.
    private func block(_ include: String, newline: String = "\n") throws -> String {
        "[include]\(newline)\tpath = \(try quotedConfigValue(include))\(newline)"
    }

    // MARK: Finding the file

    /// Which files exist in the home folder, and which one `git config
    /// --global` writes.
    nonisolated static let locations: [NamedCase<(home: Bool, xdg: Bool, writes: String)>] = [
        NamedCase("neither: ~/.gitconfig", (false, false, "home")),
        NamedCase("~/.gitconfig only", (true, false, "home")),
        NamedCase("the XDG file only: it", (false, true, "xdg")),
        NamedCase("both: ~/.gitconfig", (true, true, "home")),
    ]

    @Test("finds the file git config --global writes", arguments: locations)
    func findsGlobalConfig(_ testCase: NamedCase<(home: Bool, xdg: Bool, writes: String)>) async throws {
        let home = try Home()
        if testCase.value.home {
            try write("[core]\n\tpager = less\n", to: home.gitconfig)
        }
        if testCase.value.xdg {
            try write("[core]\n\tpager = less\n", to: home.xdgConfig)
        }
        try await withGitEnvironment(home.environment()) { () async throws in
            let found = try await getGlobalConfigFile()
            #expect(found == (testCase.value.writes == "home" ? home.gitconfig : home.xdgConfig))

            // It's the file git writes.
            let result = try await Dugite.exec(["config", "--global", "test.marker", "here"], home.path)
            try #require(result.exitCode == 0)
            #expect(String(decoding: try bytes(found), as: UTF8.self).contains("marker = here"))
        }
    }

    @Test("finds GIT_CONFIG_GLOBAL's file, and a symbolic link as it's named")
    func findsExplicitAndLinkedConfig() async throws {
        let home = try Home()
        let explicit = POSIXPath.join(home.path, "custom.gitconfig")
        try await withGitEnvironment(home.environment(global: explicit)) { () async throws in
            #expect(try await getGlobalConfigFile() == explicit)
        }

        let dotfiles = POSIXPath.join(home.path, "dotfiles/gitconfig")
        try write("", to: dotfiles)
        try FileManager.default.createSymbolicLink(atPath: home.gitconfig, withDestinationPath: dotfiles)
        try await withGitEnvironment(home.environment()) { () async throws in
            #expect(try await getGlobalConfigFile() == home.gitconfig)
        }
    }

    // MARK: Adding

    @Test("adds the include after the existing content, which keeps every byte, and overrides an earlier [user]")
    func addsAfterExistingContent() async throws {
        let home = try Home()
        let original = "# Mine\n[user]\n\tname = Global Name\n\temail = global@example.com\n[core]\n\tautocrlf = input\n"
        try write(original, to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            #expect(try await configValue("user.name", home: home) == "Global Name")

            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add))

            #expect(try bytes(home.gitconfig) == Data((original + (try block(home.include))).utf8))
            #expect(try await configValue("user.name", home: home) == "Included")
            #expect(try await configValue("user.email", home: home) == "included@example.com")
            #expect(try await configValue("core.autocrlf", home: home) == "input")

            // A second time changes nothing.
            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add) == false)
            #expect(try bytes(home.gitconfig) == Data((original + (try block(home.include))).utf8))
        }
    }

    /// A file's contents before the include is added, and after it's added
    /// and removed again.
    nonisolated static let roundTrips: [NamedCase<(original: String?, restored: String)>] = [
        NamedCase("a file that ends in a line break", ("[user]\n\tname = Global Name\n", "[user]\n\tname = Global Name\n")),
        NamedCase("a file that doesn't (a line break stays)", ("[user]\n\tname = Global Name", "[user]\n\tname = Global Name\n")),
        NamedCase("Windows line endings", ("# Caf\u{E9}\r\n[user]\r\n\tname = Global Name\r\n", "# Caf\u{E9}\r\n[user]\r\n\tname = Global Name\r\n")),
        NamedCase("an empty file", ("", "")),
        NamedCase("no file (an empty one stays)", (nil, "")),
    ]

    @Test("removing the include gives the file back as it was", arguments: roundTrips)
    func roundTrip(_ testCase: NamedCase<(original: String?, restored: String)>) async throws {
        let home = try Home()
        if let original = testCase.value.original {
            try write(original, to: home.gitconfig)
        }
        try await withGitEnvironment(home.environment()) { () async throws in
            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add))
            let text = String(decoding: try bytes(home.gitconfig), as: UTF8.self)
            let newline = text.contains("\r\n") ? "\r\n" : "\n"
            #expect(text.hasSuffix(try block(home.include, newline: newline)))
            #expect(try await configValue("user.name", home: home) == "Included")

            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .remove))

            #expect(try bytes(home.gitconfig) == Data(testCase.value.restored.utf8))
            #expect(!FileManager.default.fileExists(atPath: home.gitconfig + ".lock"))
        }
    }

    @Test("adding again moves the include after later settings, and removing it keeps them")
    func movesAfterLaterSettings() async throws {
        let home = try Home()
        let original = "[user]\n\tname = Global Name\n"
        try write(original, to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add)
            let later = "[user]\n\tname = Later Name\n"
            let installed = String(decoding: try bytes(home.gitconfig), as: UTF8.self)
            try write(installed + later, to: home.gitconfig)
            #expect(try await configValue("user.name", home: home) == "Later Name")

            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add))

            #expect(try bytes(home.gitconfig) == Data((original + later + (try block(home.include))).utf8))
            #expect(try await configValue("user.name", home: home) == "Included")

            try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .remove)
            #expect(try bytes(home.gitconfig) == Data((original + later).utf8))
        }
    }

    @Test("removing every copy keeps the user's own includes, even one git put in the include's section")
    func removesEveryCopy() async throws {
        let home = try Home()
        let mine = POSIXPath.join(home.path, "mine.gitconfig")
        try write("[user]\n\tname = Mine\n", to: mine)
        try write("[user]\n\tname = Global Name\n", to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add)
            // Git adds a value to the last section of its name: the include's.
            for path in [mine, home.include, home.include + ".backup"] {
                let result = try await Dugite.exec(["config", "--global", "--add", "include.path", path], home.path)
                try #require(result.exitCode == 0)
            }

            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .remove))

            let paths = try await Dugite.exec(["config", "--global", "--get-all", "include.path"], home.path)
            #expect(String(decoding: paths.stdout, as: UTF8.self) == "\(mine)\n\(home.include).backup\n")
            #expect(try await configValue("user.name", home: home) == "Mine")
        }
    }

    @Test("removing an include the user already removed changes nothing")
    func removesNothing() async throws {
        let home = try Home()
        let original = "[user]\n\tname = Global Name\n"
        try write(original, to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            #expect(try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .remove) == false)
            #expect(try bytes(home.gitconfig) == Data(original.utf8))

            let missing = POSIXPath.join(home.path, "missing.gitconfig")
            #expect(try await updateGlobalConfigInclude(home.include, in: missing, .remove) == false)
            #expect(!FileManager.default.fileExists(atPath: missing))
            #expect(!FileManager.default.fileExists(atPath: missing + ".lock"))
        }
    }

    // MARK: The file itself

    /// The global configuration's symbolic link to the file, as written.
    nonisolated static let links: [NamedCase<String>] = [
        NamedCase("an absolute link", "absolute"),
        NamedCase("a relative link", "relative"),
        NamedCase("a link to a link", "chain"),
    ]

    @Test("a symlinked global config stays a symlink, and the file it points at is written", arguments: links)
    func keepsSymbolicLink(_ testCase: NamedCase<String>) async throws {
        let home = try Home()
        let target = POSIXPath.join(home.path, "dotfiles/git/gitconfig")
        let original = "[user]\n\tname = Global Name\n"
        try write(original, to: target)
        let fileManager = FileManager.default
        switch testCase.value {
        case "absolute":
            try fileManager.createSymbolicLink(atPath: home.gitconfig, withDestinationPath: target)
        case "relative":
            try fileManager.createSymbolicLink(atPath: home.gitconfig, withDestinationPath: "dotfiles/git/gitconfig")
        default:
            let middle = POSIXPath.join(home.path, "dotfiles/gitconfig")
            try fileManager.createSymbolicLink(atPath: middle, withDestinationPath: "git/gitconfig")
            try fileManager.createSymbolicLink(atPath: home.gitconfig, withDestinationPath: middle)
        }
        try await withGitEnvironment(home.environment()) { () async throws in
            let found = try await getGlobalConfigFile()
            try await updateGlobalConfigInclude(home.include, in: found, .add)

            #expect(try fileManager.attributesOfItem(atPath: home.gitconfig)[.type] as? FileAttributeType == .typeSymbolicLink)
            #expect(try bytes(target) == Data((original + (try block(home.include))).utf8))
            #expect(try await configValue("user.name", home: home) == "Included")
            #expect(try fileManager.contentsOfDirectory(atPath: POSIXPath.dirname(target)) == ["gitconfig"])

            try await updateGlobalConfigInclude(home.include, in: found, .remove)
            #expect(try fileManager.attributesOfItem(atPath: home.gitconfig)[.type] as? FileAttributeType == .typeSymbolicLink)
            #expect(try bytes(target) == Data(original.utf8))
        }
    }

    @Test("keeps the file's permissions")
    func keepsPermissions() async throws {
        let home = try Home()
        try write("[user]\n\tname = Global Name\n", to: home.gitconfig)
        #expect(chmod(home.gitconfig, 0o600) == 0)
        try await withGitEnvironment(home.environment()) { () async throws in
            try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add)
            #expect(try permissions(home.gitconfig) == 0o600)
            try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .remove)
            #expect(try permissions(home.gitconfig) == 0o600)
        }
    }

    private func permissions(_ path: String) throws -> Int {
        try #require(FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int)
    }

    // MARK: Refusing

    @Test("refuses while git's lock file exists, and leaves it and the file alone; a file that needn't change isn't locked")
    func refusesWhileLocked() async throws {
        let home = try Home()
        // The include, then a later setting: adding moves it, removing removes it.
        let original = "[user]\n\tname = Global Name\n\(try block(home.include))[core]\n\tpager = less\n"
        try write(original, to: home.gitconfig)
        try write("another process", to: home.gitconfig + ".lock")
        try await withGitEnvironment(home.environment()) { () async throws in
            for change in [GlobalConfigIncludeChange.add, .remove] {
                await #expect(throws: (any Error).self) {
                    try await updateGlobalConfigInclude(home.include, in: home.gitconfig, change)
                }
            }
            #expect(try bytes(home.gitconfig) == Data(original.utf8))
            #expect(try bytes(home.gitconfig + ".lock") == Data("another process".utf8))

            let other = POSIXPath.join(home.path, "other.gitconfig")
            #expect(try await updateGlobalConfigInclude(other, in: home.gitconfig, .remove) == false)
        }
    }

    /// Files the include can't be added to without changing what git reads
    /// from the rest, or that git can't read.
    nonisolated static let unchangeable: [NamedCase<String>] = [
        NamedCase("a value continued past the end of the file", "[user]\n\tname = Global Name\\\n"),
        NamedCase("a file git can't read", "[user]\n\tname = Global Name\n[core\n"),
    ]

    @Test("refuses a change that would alter what git reads from the rest of the file", arguments: unchangeable)
    func refusesUnrelatedChanges(_ testCase: NamedCase<String>) async throws {
        let home = try Home()
        try write(testCase.value, to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            await #expect(throws: (any Error).self) {
                try await updateGlobalConfigInclude(home.include, in: home.gitconfig, .add)
            }
            #expect(try bytes(home.gitconfig) == Data(testCase.value.utf8))
            #expect(!FileManager.default.fileExists(atPath: home.gitconfig + ".lock"))
        }
    }

    @Test("refuses an include path with a line break")
    func refusesLineBreaks() async throws {
        let home = try Home()
        let original = "[user]\n\tname = Global Name\n"
        try write(original, to: home.gitconfig)
        try await withGitEnvironment(home.environment()) { () async throws in
            for path in ["/a\nb/identities.gitconfig", "/a\rb/identities.gitconfig"] {
                await #expect(throws: (any Error).self) {
                    try await updateGlobalConfigInclude(path, in: home.gitconfig, .add)
                }
            }
            #expect(try bytes(home.gitconfig) == Data(original.utf8))
        }
    }
}
