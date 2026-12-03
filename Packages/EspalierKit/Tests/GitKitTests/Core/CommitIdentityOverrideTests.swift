// These check, against real git, that `git()` commits with the identity
// the runtime supplies (`GitRuntime.commitIdentity`), and which commands it
// supplies it to. Desktop's managed-commit-identity-test.ts and
// repository-operation-test.ts check the same of its port.

import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

/// Answers every path with one source.
private struct FixedIdentity: GitCommitIdentityProvider {
    let source: CommitIdentitySource

    func commitIdentitySource(atPath path: String) async -> CommitIdentitySource {
        source
    }
}

private let mona = CommitIdentityOverride(name: "Mona Lisa", email: "mona@example.com")
private let monaIdent = "Mona Lisa <mona@example.com>"
private let joeIdent = "\(TestEnvironment.authorName) <\(TestEnvironment.authorEmail)>"
private let noIdentity = "@mona has no commit name and email yet."

/// Runs `operation` with git asking a provider that answers `source`, or
/// none when it's nil.
private func withIdentity<T>(_ source: CommitIdentitySource?, _ operation: () async throws -> T) async throws -> T {
    var runtime = TestEnvironment.runtime
    runtime.commitIdentity = source.map(FixedIdentity.init)
    return try await GitRuntime.withRuntime(runtime, operation: operation)
}

@discardableResult
private func run(_ repository: Repository, _ args: [String]) async throws -> String {
    let result = try await Dugite.exec(args, repository.path)
    guard result.exitCode == 0 else {
        throw TestSupportError("git \(args.joined(separator: " ")) failed: \(String(decoding: result.stderr, as: UTF8.self))")
    }
    return JSCompat.trim(String(decoding: result.stdout, as: UTF8.self))
}

/// The author and the committer of `revision`.
private func identities(_ repository: Repository, _ revision: String = "HEAD") async throws -> (author: String, committer: String) {
    let line = try await run(repository, ["log", "-1", "--format=%an <%ae>|%cn <%ce>", revision])
    let parts = line.split(separator: "|").map(String.init)
    try #require(parts.count == 2)
    return (parts[0], parts[1])
}

/// A repository with one commit, by Joe Bloggs.
private func repositoryWithCommit() async throws -> Repository {
    let repository = try setupEmptyRepository()
    try await makeCommit(repository, Tree(entries: [TreeEntry(path: "a.txt", contents: "a\n")]))
    return repository
}

private func everything(_ repository: Repository) async throws -> [WorkingDirectoryFileChange] {
    try await getStatusOrThrow(repository).workingDirectory.files.map { $0.withIncludeAll(true) }
}

@Suite("commit identity override", .hangGuard(minutes: 5))
struct CommitIdentityOverrideTests {
    static let commands: [NamedCase<(args: [String], usesIdentity: Bool)>] = [
        NamedCase("commit", (["commit", "-F", "-"], true)),
        NamedCase("commit after git's own options", (["-c", "core.editor=true", "--no-optional-locks", "commit"], true)),
        NamedCase("an option's value named like a command", (["-C", "commit", "status"], false)),
        NamedCase("status after git's own options", (["--no-optional-locks", "status", "--porcelain=2"], false)),
        NamedCase("a branch named commit", (["checkout", "commit"], false)),
        NamedCase("merge", (["merge", "--no-ff", "topic"], true)),
        NamedCase("merge --abort", (["merge", "--abort"], false)),
        NamedCase("rebase --continue", (["rebase", "--continue"], true)),
        NamedCase("rebase --abort", (["rebase", "--abort"], false)),
        NamedCase("cherry-pick --quit", (["cherry-pick", "--quit"], false)),
        NamedCase("revert --continue", (["revert", "--continue"], true)),
        NamedCase("stash", (["stash"], true)),
        NamedCase("stash push", (["stash", "push", "-m", "wip"], true)),
        NamedCase("stash create", (["stash", "create"], true)),
        NamedCase("stash pop", (["stash", "pop", "stash@{0}"], false)),
        NamedCase("stash drop", (["stash", "drop", "stash@{0}"], false)),
        NamedCase("an annotated tag", (["tag", "-a", "-m", "", "v1", "HEAD"], true)),
        NamedCase("tag -d", (["tag", "-d", "v1"], false)),
        NamedCase("pull", (["pull", "origin", "main"], true)),
        NamedCase("commit-tree", (["commit-tree", "-m", "x", "HEAD^{tree}"], true)),
        NamedCase("var", (["var", "GIT_AUTHOR_IDENT"], true)),
        NamedCase("a command it doesn't know", (["frobnicate"], true)),
        NamedCase("options alone", (["--version"], false)),
        NamedCase("nothing", ([], false)),
    ]

    @Test("supplies the identity to the commands that record or report one", arguments: commands)
    func classifiesCommands(_ testCase: NamedCase<(args: [String], usesIdentity: Bool)>) {
        #expect(gitCommandUsesCommitIdentity(testCase.value.args) == testCase.value.usesIdentity)
    }

    @Test("a commit is authored and committed by the override")
    func commitUsesOverride() async throws {
        let repository = try await repositoryWithCommit()
        try writeFileExactly("b.txt", "b\n", in: repository.path)

        try await withIdentity(.override(mona)) {
            _ = try await createCommit(repository, "Add b", try await everything(repository))
        }

        let tip = try await identities(repository)
        #expect(tip.author == monaIdent)
        #expect(tip.committer == monaIdent)
        // The commit before it is as it was.
        #expect(try await identities(repository, "HEAD~1").author == joeIdent)
    }

    @Test("an annotated tag and a stash record the override")
    func tagAndStashUseOverride() async throws {
        let repository = try await repositoryWithCommit()

        try await withIdentity(.override(mona)) {
            try await createTag(repository, "v1", "HEAD")
            try writeFileExactly("a.txt", "changed\n", in: repository.path)
            _ = try await git(["stash", "push", "-m", "wip"], repository.path, "test")
        }

        #expect(try await run(repository, ["for-each-ref", "--format=%(taggername) %(taggeremail)", "refs/tags/v1"]) == monaIdent)
        let stash = try await identities(repository, "refs/stash")
        #expect(stash.author == monaIdent)
        #expect(stash.committer == monaIdent)
    }

    @Test("a merge commit is the override's")
    func mergeCommitUsesOverride() async throws {
        let repository = try await repositoryWithCommit()
        try await run(repository, ["checkout", "-b", "topic"])
        try await makeCommit(repository, Tree(entries: [TreeEntry(path: "b.txt", contents: "b\n")]))
        try await run(repository, ["checkout", "master"])

        try await withIdentity(.override(mona)) {
            _ = try await git(["merge", "--no-ff", "-m", "Merge topic", "topic"], repository.path, "test")
        }

        let merge = try await identities(repository)
        #expect(merge.author == monaIdent)
        #expect(merge.committer == monaIdent)
        // The merged commit keeps its own.
        #expect(try await identities(repository, "topic").author == joeIdent)
    }

    @Test("an amend and a cherry-pick keep the commit's author, with the override as committer")
    func rewritesKeepAuthor() async throws {
        let repository = try await repositoryWithCommit()
        try await run(repository, ["checkout", "-b", "topic"])
        try await makeCommit(repository, Tree(entries: [TreeEntry(path: "b.txt", contents: "b\n")]))
        let picked = try await run(repository, ["rev-parse", "HEAD"])
        try await run(repository, ["checkout", "master"])

        try await withIdentity(.override(mona)) {
            _ = try await git(["commit", "--amend", "--no-edit"], repository.path, "test")
        }
        let amended = try await identities(repository)
        #expect(amended.author == joeIdent)
        #expect(amended.committer == monaIdent)

        try await withIdentity(.override(mona)) {
            _ = try await git(["cherry-pick", picked], repository.path, "test")
        }
        let cherryPicked = try await identities(repository)
        #expect(cherryPicked.author == joeIdent)
        #expect(cherryPicked.committer == monaIdent)
    }

    @Test("git reports the override as the identity it would commit with")
    func authorIdentityIsOverride() async throws {
        let repository = try await repositoryWithCommit()

        let identity = try await withIdentity(.override(mona)) {
            try await getAuthorIdentity(repository)
        }

        #expect(identity?.name == mona.name)
        #expect(identity?.email == mona.email)
    }

    static let gitsOwn: [NamedCase<CommitIdentitySource?>] = [
        NamedCase("no provider", nil),
        NamedCase("a provider that leaves it to git", .gitConfiguration),
    ]

    @Test("git's own identity applies", arguments: gitsOwn)
    func gitsOwnIdentity(_ testCase: NamedCase<CommitIdentitySource?>) async throws {
        let repository = try await repositoryWithCommit()
        try writeFileExactly("b.txt", "b\n", in: repository.path)

        try await withIdentity(testCase.value) {
            _ = try await createCommit(repository, "Add b", try await everything(repository))
        }

        let tip = try await identities(repository)
        #expect(tip.author == joeIdent)
        #expect(tip.committer == joeIdent)
    }

    @Test("without an identity to use, a commit fails before git runs and nothing changes")
    func unavailableBlocksCommit() async throws {
        let repository = try await repositoryWithCommit()
        let tip = try await run(repository, ["rev-parse", "HEAD"])
        try writeFileExactly("b.txt", "b\n", in: repository.path)
        try await run(repository, ["add", "b.txt"])

        try await withIdentity(.unavailable(noIdentity)) {
            await #expect(throws: CommitIdentityUnavailableError(noIdentity)) {
                try await git(["commit", "-m", "Add b"], repository.path, "test")
            }
            await #expect(throws: CommitIdentityUnavailableError(noIdentity)) {
                try await git(["stash", "push"], repository.path, "test")
            }
            await #expect(throws: CommitIdentityUnavailableError(noIdentity)) {
                try await createTag(repository, "v1", "HEAD")
            }
        }

        #expect(try await run(repository, ["rev-parse", "HEAD"]) == tip)
        // Still staged, not stashed, and no tag or stash exists.
        #expect(try await run(repository, ["status", "--porcelain"]) == "A  b.txt")
        #expect(try await run(repository, ["for-each-ref", "refs/tags", "refs/stash"]).isEmpty)
    }

    @Test("without an identity to use, commands that record none still run")
    func unavailableLeavesOtherCommands() async throws {
        // Stopped in a conflicted merge of master into other-branch.
        let repository = try await setupConflictedRepo()
        #expect(await isMergeHeadSet(repository))

        try await withIdentity(.unavailable(noIdentity)) {
            #expect(try await getStatusOrThrow(repository).workingDirectory.files.map(\.path) == ["foo"])
            try await abortMerge(repository)
            _ = try await git(["checkout", "-b", "another"], repository.path, "test")
            _ = try await git(["reset", "--hard", "master"], repository.path, "test")
        }

        #expect(await isMergeHeadSet(repository) == false)
        #expect(try await run(repository, ["rev-parse", "--abbrev-ref", "HEAD"]) == "another")
        #expect(try await run(repository, ["rev-parse", "HEAD"]) == (try await run(repository, ["rev-parse", "master"])))
    }

    @Test("a whole identity the caller passes wins, and the provider isn't needed")
    func callersIdentityWins() async throws {
        let repository = try await repositoryWithCommit()
        let ada: [String: String?] = [
            "GIT_AUTHOR_NAME": "Ada",
            "GIT_AUTHOR_EMAIL": "ada@example.com",
            "GIT_COMMITTER_NAME": "Ada",
            "GIT_COMMITTER_EMAIL": "ada@example.com",
        ]

        for source in [CommitIdentitySource.override(mona), .unavailable(noIdentity)] {
            try await withIdentity(source) {
                _ = try await git(
                    ["commit", "--allow-empty", "-m", "Empty"],
                    repository.path,
                    "test",
                    options: GitExecutionOptions(env: ada)
                )
            }
            let tip = try await identities(repository)
            #expect(tip.author == "Ada <ada@example.com>")
            #expect(tip.committer == "Ada <ada@example.com>")
        }
    }
}
