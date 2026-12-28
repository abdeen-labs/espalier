// Repository Settings (⌥⌘,): Remotes (with the repository's account: a
// GitHub repository's, of its server's accounts, or one without a GitHub
// repository, of every server's), Ignored Files, Git Config, and Fork
// Behavior for forks; one
// Save that applies what changed in order (the account, those of remotes
// on other GitHub servers, the remotes
// removed, the remotes' URLs, the remotes added, the .gitignore, the fork's
// target, the author, the SSH key) and lists what failed, staying open then. Each write
// is a state-layer intent: `updateRepositoryAccount`,
// `updateRemoteAccount`, `removeRemote`,
// `setRemoteURL`, `addRemote`, `saveGitIgnore`,
// `setForkContributionTarget`, `saveGitAuthor`, and `saveSSHKey`.

import EspalierCore
import EspalierSupport
import GitHubKit
import GitKit
import SwiftUI

/// A remote as the Remotes pane edits it.
nonisolated struct RemoteDraft: Identifiable, Equatable, Sendable {
    let id: UUID
    /// The remote's name in the repository; nil for one being added.
    var existingName: String?
    /// The name: the remote's own, or the new one's as typed.
    var name: String
    var url: String

    init(id: UUID = UUID(), existingName: String? = nil, name: String = "", url: String = "") {
        self.id = id
        self.existingName = existingName
        self.name = name
        self.url = url
    }

    /// Whether the remote is being added.
    var isNew: Bool {
        existingName == nil
    }

    /// Whether the remote is one being added with nothing typed yet.
    var isBlank: Bool {
        isNew && JSCompat.trim(name).isEmpty && JSCompat.trim(url).isEmpty
    }
}

/// A pane of Repository Settings.
nonisolated enum RepositorySettingsPane: String, CaseIterable, Sendable, Identifiable {
    case remote, ignoredFiles, gitConfig, forkBehavior

    var id: String {
        rawValue
    }

    var title: String {
        switch self {
        case .remote: "Remotes"
        case .ignoredFiles: "Ignored Files"
        case .gitConfig: "Git Config"
        case .forkBehavior: "Fork Behavior"
        }
    }
}

/// Repository Settings' state: what each pane shows and what changed.
@MainActor @Observable
final class RepositorySettingsModel {
    @ObservationIgnored let repository: RepositoryModel
    @ObservationIgnored let app: AppModel
    var pane: RepositorySettingsPane = .remote

    // MARK: Remotes

    /// The user's remotes when the sheet opened, the current one first, as
    /// edited since, then those being added.
    var remotes: [RemoteDraft]
    /// The names of the remotes removed in the sheet, in order.
    private(set) var removedRemoteNames: [String] = []

    /// The account chosen for the repository (nil: none), as it was when
    /// the sheet opened until another is chosen.
    var chosenAccount: AccountIdentity?
    /// The repository's account when the sheet opened.
    private let openingAccount: AccountIdentity?

    /// The accounts chosen in the sheet for remotes on other GitHub servers,
    /// by the server's endpoint (nil: ask next time).
    var chosenRemoteAccounts: [String: AccountIdentity?] = [:]

    /// The SSH key the repository's configuration chooses, as last read or
    /// saved; nil until it's read.
    private(set) var sshKey: RepositorySSHKey?
    /// The SSH key's path being edited, empty for ssh's own choice.
    var sshKeyPath = ""

    // MARK: Ignored files

    /// The root .gitignore, or nil when there's none (or until it's read).
    var ignoreText: String? {
        didSet {
            if isLoaded {
                ignoreTextHasChanged = true
            }
        }
    }
    private(set) var ignoreTextHasChanged = false

    // MARK: Git config

    private(set) var gitAuthor: RepositoryGitAuthor?
    var gitConfigLocation: GitConfigLocation = .global {
        didSet {
            guard gitConfigLocation != oldValue, let gitAuthor else {
                return
            }
            if gitConfigLocation == .local, oldValue == .global, authorName.isEmpty, authorEmail.isEmpty {
                authorName = gitAuthor.name(for: .local)
                authorEmail = gitAuthor.email(for: .local)
            }
        }
    }
    /// The local name and email being edited.
    var authorName = ""
    var authorEmail = ""
    /// Whether Other was picked in the email pop-up, whatever the address.
    private var choosesOtherEmail = false

    // MARK: Fork behavior

    var forkTarget: ForkContributionTarget

    // MARK: Status

    private(set) var isLoaded = false
    private(set) var isSaving = false
    /// What failed: reading the .gitignore or the config, or saving.
    private(set) var errors: [String] = []

    init(repository: RepositoryModel, app: AppModel) {
        self.repository = repository
        self.app = app
        remotes = Self.drafts(for: repository.gitState.remotes)
        openingAccount = repository.record.accountIdentity
        chosenAccount = openingAccount
        forkTarget = getForkContributionTarget(repository.record)
    }

    /// The user's remotes as the pane lists them: the current one first,
    /// then the others in their order.
    private static func drafts(for remotes: RemotesSnapshot) -> [RemoteDraft] {
        let current = remotes.currentRemote?.name
        let isCurrent = { (remote: Remote) in current.map { JSCompat.strictEquals($0, remote.name) } ?? false }
        let listed = remotes.userRemotes.filter(isCurrent) + remotes.userRemotes.filter { !isCurrent($0) }
        return listed.map { RemoteDraft(existingName: $0.name, name: $0.name, url: $0.url) }
    }

    /// Adds an empty remote to fill in.
    func addRemote() {
        remotes.append(RemoteDraft())
    }

    /// Takes the remote `id` off the list: one being added is forgotten; one
    /// of the repository's is removed on Save.
    func removeRemote(_ id: RemoteDraft.ID) {
        guard let index = remotes.firstIndex(where: { $0.id == id }) else {
            return
        }
        if let name = remotes[index].existingName {
            removedRemoteNames.append(name)
        }
        remotes.remove(at: index)
    }

    /// What about the remotes stops Save: one without a name or a URL, or a
    /// name two of them would share. A new remote with neither isn't in
    /// Save's way: Save leaves it out.
    var remotesProblem: String? {
        var names: Set<ExactString> = []
        for remote in remotes where !remote.isBlank {
            let name = JSCompat.trim(remote.name)
            if name.isEmpty || JSCompat.trim(remote.url).isEmpty {
                return remote.isNew ? "A new remote needs a name and a URL." : "The remote \(name) needs a URL."
            }
            if !names.insert(ExactString(name)).inserted {
                return "Two remotes can't share the name \(name)."
            }
        }
        return nil
    }

    /// The API endpoint of the repository's GitHub repository, if it has
    /// one: its account is on that server.
    var endpoint: String? {
        repository.record.gitHubRepository?.endpoint
    }

    /// The accounts the repository can be assigned: those signed in to its
    /// GitHub repository's server, or without one, every signed-in account,
    /// by host.
    var accountChoices: [Account] {
        if let endpoint {
            return app.accounts.accounts(onEndpoint: endpoint)
        }
        return groupAccountsForPicker(app.accounts.accounts).flatMap(\.accounts)
    }

    /// The account the repository has, when it isn't signed in: it's
    /// listed, and can't be chosen again.
    var signedOutAccount: AccountIdentity? {
        guard let identity = repository.record.accountIdentity, app.accounts.account(identity) == nil else {
            return nil
        }
        return identity
    }

    /// Whether the repository's account shows: a GitHub repository's
    /// always; without one, while an account is signed in or it has one.
    var showsAccount: Bool {
        endpoint != nil || repository.record.accountIdentity != nil || !app.accounts.accounts.isEmpty
    }

    /// The other GitHub servers the HTTPS remotes are on where the account
    /// is the user's to choose: those with several accounts signed in, or
    /// one chosen before.
    var remoteServers: [RemoteServerAccounts] {
        let record = repository.record
        let known = app.accounts.accounts.map(\.endpoint) + record.remoteAccounts.map(\.endpoint)
        var servers: [RemoteServerAccounts] = []
        for remote in remotes {
            guard let parsed = parseRemote(JSCompat.trim(remote.url)), parsed.protocol == .https,
                  let server = known.first(where: { remoteMatchesEndpoint(parsed, $0) }),
                  server != endpoint, !servers.contains(where: { $0.endpoint == server })
            else {
                continue
            }
            let accounts = app.accounts.accounts(onEndpoint: server)
            let chosen = record.remoteAccount(on: server)?.identity
            if accounts.count > 1 || chosen != nil {
                servers.append(RemoteServerAccounts(
                    endpoint: server,
                    accounts: accounts,
                    signedOut: chosen.flatMap { app.accounts.account($0) == nil ? $0 : nil }
                ))
            }
        }
        return servers
    }

    /// Whether the SSH key shows: when a remote is reached over SSH, or the
    /// repository has a key or command of its own.
    var showsSSHKey: Bool {
        guard let sshKey else {
            return false
        }
        return sshKey != .standard || remotes.contains { isSSHRemoteURL(JSCompat.trim($0.url)) }
    }

    /// The account the remotes on `endpoint` use: as chosen in the sheet, or
    /// else the repository's choice (nil: none yet).
    func remoteAccount(on endpoint: String) -> AccountIdentity? {
        chosenRemoteAccounts[endpoint] ?? repository.record.remoteAccount(on: endpoint)?.identity
    }

    /// Whether another account than the repository's was chosen. One
    /// assigned elsewhere while the sheet is open stays unless the user
    /// chooses another.
    var accountHasChanged: Bool {
        chosenAccount != openingAccount
    }

    /// The panes: Fork Behavior only for forks.
    var panes: [RepositorySettingsPane] {
        isRepositoryWithForkedGitHubRepository(repository.record) ? RepositorySettingsPane.allCases : [.remote, .ignoredFiles, .gitConfig]
    }

    /// The account chosen for the repository, whose addresses the author
    /// form offers.
    var account: Account? {
        chosenAccount.flatMap { app.accounts.account($0) }
    }

    /// Whether the author's name stops Save.
    var authorNameProblem: String? {
        gitConfigLocation == .local && !gitAuthorNameIsValid(authorName) ? invalidGitAuthorNameMessage : nil
    }

    /// The account's addresses the email pop-up offers.
    var authorEmailChoices: [GitAuthorEmailChoice] {
        gitAuthorEmailChoices(for: account.map { [$0] } ?? [])
    }

    /// The email pop-up's choice for the local email: Other once picked, or
    /// for an address that isn't the account's.
    var authorEmailSelection: GitAuthorEmailSelection {
        choosesOtherEmail ? .other : .showing(authorEmail, choices: authorEmailChoices)
    }

    /// Picks from the email pop-up: an account's address becomes the email;
    /// Other keeps the email for the field to edit.
    func selectAuthorEmail(_ selection: GitAuthorEmailSelection) {
        switch selection {
        case .account(let email):
            choosesOtherEmail = false
            authorEmail = email
        case .other:
            choosesOtherEmail = true
        case .none:
            break
        }
    }

    /// Whether commits with the typed local email are attributed to the
    /// account, shown under the email field.
    var authorEmailAttribution: GitEmailAttribution? {
        guard gitConfigLocation == .local, authorEmailChoices.isEmpty || authorEmailSelection == .other else {
            return nil
        }
        return gitEmailAttribution(authorEmail, accounts: account.map { [$0] } ?? [])
    }

    var canSave: Bool {
        isLoaded && !isSaving && authorNameProblem == nil && remotesProblem == nil
    }

    /// Reads the .gitignore and the author settings.
    func load() async {
        var errors: [String] = []
        do throws(OperationError) {
            ignoreText = try await repository.readGitIgnore()
        } catch {
            errors.append("Couldn't read .gitignore: \(error.message)")
        }
        do throws(OperationError) {
            let author = try await repository.loadGitAuthor()
            gitAuthor = author
            gitConfigLocation = author.location
            authorName = author.name(for: .local)
            authorEmail = author.email(for: .local)
            choosesOtherEmail = false
        } catch {
            errors.append(error.message)
        }
        await loadSSHKey(&errors)
        self.errors = errors
        isLoaded = true
    }

    /// Reads the SSH key, its path shown with the home folder as `~`.
    private func loadSSHKey(_ errors: inout [String]) async {
        do throws(OperationError) {
            let key = try await repository.loadSSHKey()
            sshKey = key
            if case .key(let path) = key {
                sshKeyPath = RepositoryRowContent.abbreviatedPath(path)
            } else {
                sshKeyPath = ""
            }
        } catch {
            errors.append("Couldn't read the SSH key: \(error.message)")
        }
    }

    /// Saves what changed, in order. Returns whether everything was saved;
    /// otherwise `errors` says what wasn't.
    func save() async -> Bool {
        guard canSave else {
            return false
        }
        isSaving = true
        defer { isSaving = false }
        var errors: [String] = []

        if accountHasChanged {
            do throws(OperationError) {
                // The account's server too: the repository may have moved
                // to another since it was chosen.
                try await app.updateRepositoryAccount(repository.id, login: chosenAccount?.login, endpoint: chosenAccount?.endpoint)
            } catch {
                errors.append("Couldn't change the account: \(error.message)")
            }
        }

        for (endpoint, account) in chosenRemoteAccounts where account != repository.record.remoteAccount(on: endpoint)?.identity {
            do throws(OperationError) {
                try app.updateRemoteAccount(repository.id, endpoint: endpoint, login: account?.login)
            } catch {
                errors.append("Couldn't change the account for \(friendlyHost(ofEndpoint: endpoint)): \(error.message)")
            }
        }

        errors += await saveRemotes()

        if ignoreTextHasChanged, let ignoreText {
            do throws(OperationError) {
                try await repository.saveGitIgnore(ignoreText)
                ignoreTextHasChanged = false
            } catch {
                errors.append("Couldn't save .gitignore: \(error.message)")
            }
        }

        if forkTarget != getForkContributionTarget(repository.record) {
            app.setForkContributionTarget(forkTarget, for: repository.id)
        }

        if let gitAuthor {
            do throws(OperationError) {
                try await repository.saveGitAuthor(gitConfigLocation, name: authorName, email: authorEmail, loaded: gitAuthor)
            } catch {
                errors.append(error.message)
            }
        }

        if let sshKey {
            do throws(OperationError) {
                try await repository.saveSSHKey(sshKeyPath, loaded: sshKey)
                await loadSSHKey(&errors)
            } catch {
                errors.append("Couldn't save the SSH key: \(error.message)")
            }
        }

        self.errors = errors
        return errors.isEmpty
    }
}

extension RepositorySettingsModel {
    /// Applies the remotes' changes: those removed, then the URLs of those
    /// kept, then those added, but the ones with nothing typed, which leave
    /// the list. What's applied leaves the changes to make, so a Save after
    /// one that failed applies only the rest.
    ///
    /// - Returns: What failed.
    fileprivate func saveRemotes() async -> [String] {
        var errors: [String] = []
        remotes.removeAll(where: \.isBlank)

        for name in removedRemoteNames {
            do throws(OperationError) {
                try await repository.sync.removeRemote(name)
                removedRemoteNames.removeAll { JSCompat.strictEquals($0, name) }
            } catch {
                errors.append("Couldn't remove the remote \(name): \(error.message)")
            }
        }

        for remote in remotes {
            do throws(OperationError) {
                if let name = remote.existingName {
                    // An unchanged URL changes nothing.
                    try await repository.sync.setRemoteURL(remote.url, for: name)
                } else {
                    let name = JSCompat.trim(remote.name)
                    try await repository.sync.addRemote(named: name, url: remote.url)
                    if let index = remotes.firstIndex(where: { $0.id == remote.id }) {
                        remotes[index].existingName = name
                        remotes[index].name = name
                    }
                }
            } catch {
                errors.append(remote.isNew
                    ? "Couldn't add the remote \(JSCompat.trim(remote.name)): \(error.message)"
                    : "Couldn't set the URL of the remote \(remote.name): \(error.message)")
            }
        }
        return errors
    }
}

/// Repository Settings.
struct RepositorySettingsSheet: View {
    static let sheetID = "repository.settings"

    @State var model: RepositorySettingsModel
    @Environment(WindowContext.self) private var context
    @Environment(\.dismissModal) private var dismiss

    var body: some View {
        RepositorySettingsForm(model: model, cancel: { dismiss() }, save: save, publish: publish)
            .task {
                if !model.isLoaded {
                    await model.load()
                }
            }
    }

    private func save() {
        let model = model
        Task {
            if await model.save() {
                dismiss()
            }
        }
    }

    /// No remote: Publish, on top of the settings.
    private func publish() {
        PublishRepositorySheet.present(for: model.repository, in: context)
    }

    static func present(for repository: RepositoryModel, in context: WindowContext) {
        context.state.isRepositoryPopoverPresented = false
        let model = RepositorySettingsModel(repository: repository, app: context.app)
        context.modals.presentSheet(id: sheetID) {
            RepositorySettingsSheet(model: model)
        }
    }
}

/// Repository Settings' form: the panes, then the errors and the buttons.
struct RepositorySettingsForm: View {
    @Bindable var model: RepositorySettingsModel
    var cancel: () -> Void = {}
    var save: () -> Void = {}
    var publish: () -> Void = {}
    @Environment(\.motion) private var motion

    var body: some View {
        SheetScaffold("Repository Settings", width: Metrics.Sheet.terminalWidth) {
            // The panes' tabs, centered, as a tab view's.
            CapsuleSegmentedControl(
                "Pane",
                selection: $model.pane,
                segments: model.panes.map { CapsuleSegment($0.title, value: $0) }
            )
            .frame(maxWidth: .infinity)

            // Every pane fits the area's height, so choosing another never
            // resizes the sheet; the panes crossfade (0.15 s). The ignored
            // files' editor fills it.
            Group {
                switch model.pane {
                case .remote:
                    RemotePane(
                        remotes: $model.remotes,
                        hasRemovedRemotes: !model.removedRemoteNames.isEmpty,
                        problem: model.remotesProblem,
                        account: !model.showsAccount ? nil : RemotePaneAccount(
                            accounts: model.accountChoices,
                            signedOut: model.signedOutAccount,
                            isOnGitHub: model.endpoint != nil,
                            commitsAsAccount: model.app.commitIdentities.mode == .accounts,
                            selection: $model.chosenAccount
                        ),
                        servers: model.remoteServers,
                        serverAccount: { endpoint in
                            Binding { model.remoteAccount(on: endpoint) } set: { model.chosenRemoteAccounts[endpoint] = .some($0) }
                        },
                        sshKey: !model.showsSSHKey ? nil : RemotePaneSSHKey(
                            path: $model.sshKeyPath,
                            otherCommand: {
                                if case .command(let command)? = model.sshKey { command } else { nil }
                            }()
                        ),
                        add: { model.addRemote() },
                        remove: { model.removeRemote($0) },
                        publish: publish
                    )
                case .ignoredFiles:
                    IgnoredFilesPane(text: Binding(get: { model.ignoreText ?? "" }, set: { model.ignoreText = $0 }), isLoaded: model.isLoaded)
                        .frame(height: Metrics.Sheet.listHeight)
                case .gitConfig:
                    GitConfigPane(model: model)
                case .forkBehavior:
                    if let content = ForkSettingsContent(record: model.repository.record, target: model.forkTarget) {
                        ForkBehaviorPane(content: content, target: $model.forkTarget)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .id(model.pane)
            .transition(motion.animates ? .opacity : .identity)
            .frame(minHeight: Metrics.Sheet.listHeight, alignment: .top)
            .motion(Motion.leave, value: model.pane)

            // What failed fades in over 0.22 s and out over 0.15 s. It
            // comes with the form enabling again, which draws at once, so
            // the buttons below move at once too.
            ForEach(model.errors, id: \.self) { error in
                FieldMessage(error, kind: .error)
                    .barTransition()
            }
        } buttons: {
            SheetButtons(
                "Save",
                isConfirmDisabled: !model.canSave,
                isWorking: model.isSaving,
                cancel: cancel,
                confirm: save
            )
        }
    }
}
