// Ported from desktop/app/test/unit/ui/create-repository-account-test.tsx
// and repository-settings-account-test.tsx (desktop #23255), where they
// check behavior.
//
// Choosing the account of a repository without a GitHub repository: Create
// offers the signed-in accounts and starts on none, and sends none for an
// account signed out since it was chosen. Repository Settings offers every
// server's accounts (a GitHub repository only its server's), lists one
// signed out apart, gives, changes, and clears the account, and assigns
// none on a server the repository has left since it was chosen.

@testable import EspalierCore
import EspalierCoreTestSupport
import Foundation
import GitHubKit
import Testing
import TestSupport
@testable import EspalierUI

@Suite("Repository account choice", .offline, .hangGuard(minutes: 5)) @MainActor
struct RepositoryAccountChoiceTests {
    private nonisolated static func account(_ login: String, id: Int, endpoint: String = "https://api.github.com") -> Account {
        Account(login: login, endpoint: endpoint, token: "\(login)-\(id)-token", emails: [], avatarURL: "", id: id, name: login)
    }

    private let mona = Self.account("mona", id: 1)
    private let hubot = Self.account("hubot", id: 2)
    /// Another mona, on an Enterprise server.
    private let enterpriseMona = Self.account("mona", id: 3, endpoint: "https://ghe.example.com/api/v3")

    // MARK: Create

    @Test("Create starts on no account, offers each signed-in one, and sends none for one signed out since")
    func create() async throws {
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        let sheet = CreateRepositorySheetModel(app: app)
        // No account signed in: no pop-up.
        #expect(sheet.accounts.isEmpty)

        try await harness.signIn([enterpriseMona, mona], to: app)
        #expect(sheet.accounts.map(\.identity) == [mona.identity, enterpriseMona.identity])
        #expect(sheet.request.account == nil)

        sheet.chosenAccount = enterpriseMona.identity
        #expect(sheet.request.account == enterpriseMona.identity)

        try await app.accounts.signOut(enterpriseMona)
        #expect(sheet.request.account == nil)
        await app.idle()
    }

    // MARK: Repository Settings

    @Test("Settings offers a repository without a GitHub repository every server's accounts, and Save gives, changes, and clears one")
    func settingsLocalRepository() async throws {
        try await withIsolatedGitConfig { _ in
            let harness = try AppHarness()
            let app = await harness.loadedApp()
            let repository = try await harness.addAndSelect(try setupEmptyRepository(), to: app)
            #expect(!RepositorySettingsModel(repository: repository, app: app).showsAccount)

            try await harness.signIn([enterpriseMona, mona, hubot], to: app)
            for chosen in [enterpriseMona.identity, hubot.identity, nil] {
                let model = RepositorySettingsModel(repository: repository, app: app)
                await model.load()
                #expect(model.showsAccount)
                #expect(model.accountChoices.map(\.identity) == [mona.identity, hubot.identity, enterpriseMona.identity])
                model.chosenAccount = chosen

                #expect(await model.save())

                #expect(repository.record.accountIdentity == chosen)
                #expect(repository.record.gitHubRepository == nil)
            }
            await app.idle()
        }
    }

    @Test("Settings lists a repository's account that signed out apart, and keeps it until another is chosen")
    func settingsSignedOut() async throws {
        try await withIsolatedGitConfig { _ in
            let harness = try AppHarness()
            let app = await harness.loadedApp()
            try await harness.signIn([mona, enterpriseMona], to: app)
            let repository = try await harness.addAndSelect(try setupEmptyRepository(), to: app)
            try await app.updateRepositoryAccount(repository.id, login: enterpriseMona.login, endpoint: enterpriseMona.endpoint)
            try await app.accounts.signOut(enterpriseMona, confirmed: [.signOutAccount])

            let model = RepositorySettingsModel(repository: repository, app: app)
            await model.load()

            #expect(model.signedOutAccount == enterpriseMona.identity)
            #expect(model.chosenAccount == enterpriseMona.identity)
            #expect(model.accountChoices.map(\.identity) == [mona.identity])
            #expect(await model.save())
            #expect(repository.record.accountIdentity == enterpriseMona.identity)
            await app.idle()
        }
    }

    @Test("Settings offers a GitHub repository its server's accounts only")
    func settingsGitHubRepository() async throws {
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        try await harness.signIn([enterpriseMona, mona, hubot], to: app)
        let repository = try await harness.addAndSelect(try setupEmptyRepository(), to: app)
        app.updateRecord(repository.id) { $0.gitHubRepository = ModelFixtures.gitHubRepository() }

        let model = RepositorySettingsModel(repository: repository, app: app)

        #expect(model.accountChoices.map(\.identity) == [mona.identity, hubot.identity])
        await app.idle()
    }

    @Test("an account chosen in Settings isn't assigned once the repository is on another server")
    func settingsRepositoryMoved() async throws {
        try await withIsolatedGitConfig { _ in
            let harness = try AppHarness()
            let app = await harness.loadedApp()
            try await harness.signIn([mona, enterpriseMona], to: app)
            let repository = try await harness.addAndSelect(try setupEmptyRepository(), to: app)
            let model = RepositorySettingsModel(repository: repository, app: app)
            await model.load()
            model.chosenAccount = enterpriseMona.identity

            // Meanwhile the repository is found on GitHub.com, where a mona
            // is signed in too.
            app.updateRecord(repository.id) { $0.gitHubRepository = ModelFixtures.gitHubRepository() }

            #expect(!(await model.save()))
            #expect(model.errors.count == 1)
            #expect(repository.record.accountLogin == nil)
            await app.idle()
        }
    }
}
