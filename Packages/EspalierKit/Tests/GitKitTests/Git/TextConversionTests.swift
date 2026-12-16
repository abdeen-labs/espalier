// `isTextConverted` remembers that a repository's configuration has no
// textconv driver. These check that it sees one arrive, wherever git reads
// configuration from.
//
// Each test runs inside `withIsolatedGitConfig`, except the one about the
// bundled git's own system configuration.

import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@Suite("git/diff text conversion")
struct TextConversionTests {
    /// Where a textconv driver arrives.
    enum Place: Sendable {
        case localConfig
        case worktreeConfig
        case globalConfig
        case includedFile
        case relativelyIncludedFile
        case homeIncludedFile
        case nestedInclude
        case directoryConditionInclude
        case branchConditionInclude
    }

    private static let driver = "[diff \"upper\"]\n\ttextconv = cat\n"
    private static let placeholder = "[espalier]\n\ttest = true\n"

    private static func write(_ contents: String, to path: String) throws {
        try Data(contents.utf8).write(to: URL(exactFilePath: path))
    }

    /// A repository whose file.txt takes the `upper` diff driver, which
    /// nothing configures yet.
    private static func setupRepository() throws -> Repository {
        let repository = try setupEmptyRepository()
        try write("*.txt diff=upper\n", to: POSIXPath.join(repository.path, ".gitattributes"))
        try write("text\n", to: POSIXPath.join(repository.path, "file.txt"))
        return repository
    }

    @Test(
        "sees a textconv driver that arrives after a file was found unconverted",
        arguments: [
            NamedCase("in the local configuration", Place.localConfig),
            NamedCase("in the worktree's configuration", Place.worktreeConfig),
            NamedCase("in the global configuration", Place.globalConfig),
            NamedCase("in an included file", Place.includedFile),
            NamedCase("in a file included by a relative path", Place.relativelyIncludedFile),
            NamedCase("in a file included from the home directory", Place.homeIncludedFile),
            NamedCase("in a file an included file starts to include", Place.nestedInclude),
            NamedCase("in a file included for the repository's directory", Place.directoryConditionInclude),
            NamedCase("through an include for a branch, on checking it out", Place.branchConditionInclude),
        ]
    )
    func laterTextConv(_ testCase: NamedCase<Place>) async throws {
        try await withIsolatedGitConfig { globalConfig in
            let home = try createTempDirectory()
            try await withGitEnvironment(["HOME": home]) {
                let repository = try Self.setupRepository()
                let gitDirectory = POSIXPath.join(repository.path, ".git")
                let outside = POSIXPath.join(try createTempDirectory(), "extra.cfg")
                // The file the driver is written to, when it's a file's
                // contents that change.
                var target: String?

                switch testCase.value {
                case .localConfig, .globalConfig:
                    break
                case .worktreeConfig:
                    try await setConfigValue(repository, "extensions.worktreeConfig", "true")
                    try await git(["config", "--worktree", "espalier.test", "true"], repository.path, "setup")
                case .includedFile:
                    try Self.write(Self.placeholder, to: outside)
                    try await setConfigValue(repository, "include.path", outside)
                    target = outside
                case .relativelyIncludedFile:
                    let included = POSIXPath.join(gitDirectory, "extra.cfg")
                    try Self.write(Self.placeholder, to: included)
                    try await setConfigValue(repository, "include.path", "extra.cfg")
                    target = included
                case .homeIncludedFile:
                    let included = POSIXPath.join(home, "extra.cfg")
                    try Self.write(Self.placeholder, to: included)
                    try Self.write("[include]\n\tpath = ~/extra.cfg\n", to: globalConfig)
                    target = included
                case .nestedInclude:
                    try Self.write(Self.placeholder, to: outside)
                    try Self.write(Self.driver, to: POSIXPath.join(home, "driver.cfg"))
                    try await setConfigValue(repository, "include.path", outside)
                case .directoryConditionInclude:
                    try Self.write(Self.placeholder, to: outside)
                    try await setConfigValue(repository, "includeIf.gitdir:/.path", outside)
                    target = outside
                case .branchConditionInclude:
                    try Self.write(Self.driver, to: outside)
                    try await setConfigValue(repository, "includeIf.onbranch:other.path", outside)
                }

                #expect(await isTextConverted(repository, "file.txt") == false)

                switch testCase.value {
                case .localConfig:
                    try await setConfigValue(repository, "diff.upper.textconv", "cat")
                case .worktreeConfig:
                    try await git(["config", "--worktree", "diff.upper.textconv", "cat"], repository.path, "setup")
                case .globalConfig:
                    try Self.write(Self.driver, to: globalConfig)
                case .nestedInclude:
                    try Self.write("[include]\n\tpath = \(POSIXPath.join(home, "driver.cfg"))\n", to: outside)
                case .branchConditionInclude:
                    try await git(["checkout", "-b", "other"], repository.path, "setup")
                case .includedFile, .relativelyIncludedFile, .homeIncludedFile, .directoryConditionInclude:
                    try Self.write(Self.driver, to: try #require(target))
                }

                #expect(await isTextConverted(repository, "file.txt"))
            }
        }
    }

    @Test("answers without running git once it knows the configuration has no textconv driver, under the bundled git's system configuration")
    func answersWithoutGit() async throws {
        let trace = POSIXPath.join(try createTempDirectory(), "trace")
        try await withGitEnvironment(["GIT_TRACE": trace]) {
            let repository = try Self.setupRepository()

            #expect(await isTextConverted(repository, "file.txt") == false)
            let traced = try Data(contentsOf: URL(exactFilePath: trace)).count
            #expect(traced > 0)

            #expect(await isTextConverted(repository, "file.txt") == false)
            #expect(try Data(contentsOf: URL(exactFilePath: trace)).count == traced)
        }
    }
}
