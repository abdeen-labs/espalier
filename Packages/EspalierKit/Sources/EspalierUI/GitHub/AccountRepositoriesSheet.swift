// Ported from desktop/app/src/ui/repository-account/manage-account-repositories-dialog.tsx
//
// Settings ▸ Accounts' Repositories…: which of the repositories in the list
// on an account's server use it. Each repository is a checkbox, checked
// when it's assigned to the account; one assigned to another account names
// it. Save assigns the account to the checked ones and leaves the ones
// unchecked that used it without an account. The sheet also opens when a
// new account signs in while the pane shows, with the repositories that
// have no account checked for it.

import EspalierCore
import GitHubKit
import SwiftUI

/// What the sheet shows.
nonisolated struct AccountRepositoriesContent: Sendable, Equatable {
    var login: String
    /// The server's host: `GitHub.com`, `ghe.example.com`.
    var host: String
    var repositories: [AccountRepositoryChoice]

    var title: String {
        "Repositories for @\(login)"
    }

    var message: String {
        repositories.isEmpty
            ? "None of your repositories are on \(host)."
            : "Choose the repositories that use @\(login) on \(host). Unchecking one that uses it leaves it without an account."
    }

    /// The account a row names after the repository: the one it's assigned,
    /// when that's another.
    func otherAccount(of repository: AccountRepositoryChoice) -> String? {
        repository.assignedLogin.flatMap { isSameLogin($0, login) ? nil : "@\($0)" }
    }
}

/// The sheet's form: the repositories, and Save.
struct AccountRepositoriesForm: View {
    let content: AccountRepositoriesContent
    @Binding var selection: Set<RepositoryID>
    /// Whether Save would change anything.
    var hasChanges = true
    var isSaving = false
    let cancel: () -> Void
    let save: () -> Void

    var body: some View {
        SheetScaffold(content.title, message: content.message) {
            if !content.repositories.isEmpty {
                List {
                    ForEach(content.repositories) { repository in
                        row(repository)
                            .listRowInsets(EdgeInsets(top: 1, leading: Metrics.ListRow.inset, bottom: 1, trailing: Metrics.ListRow.inset))
                            .listRowSeparator(.hidden)
                            .listRowBackground(Color.clear)
                    }
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .unbouncedList(fadesEdges: true)
                .frame(height: Metrics.Sheet.listHeight)
                .sheetListCard()
                .disabled(isSaving)
            }
        } buttons: {
            if content.repositories.isEmpty {
                Spacer()
                SheetDismissButton("Close", action: cancel)
            } else {
                SheetButtons("Save", isConfirmDisabled: !hasChanges, isWorking: isSaving, cancel: cancel, confirm: save)
            }
        }
    }

    private func row(_ repository: AccountRepositoryChoice) -> some View {
        HStack(spacing: Metrics.insetSmall) {
            Toggle(repository.fullName, isOn: Binding {
                selection.contains(repository.id)
            } set: { isOn in
                if isOn {
                    selection.insert(repository.id)
                } else {
                    selection.remove(repository.id)
                }
            })
            .toggleStyle(.checkboxMark)
            .font(Typography.row)
            .lineLimit(1)
            .truncationMode(.middle)
            Spacer(minLength: Metrics.grid)
            if let other = content.otherAccount(of: repository) {
                Text(other)
                    .font(Typography.secondary)
                    .foregroundStyle(.text3)
                    .lineLimit(1)
                    .fixedSize()
                    .accessibilityLabel("Uses \(other)")
            }
        }
    }
}

/// The sheet, on the window's models.
struct AccountRepositoriesSheet: View {
    static let sheetID = "espalier.github.accountRepositories"

    let account: AccountIdentity
    @Environment(WindowContext.self) private var context
    @Environment(\.dismissModal) private var dismissModal
    @State private var selection: Set<RepositoryID>
    @State private var isSaving = false
    /// The repositories assigned to the account when the sheet opened.
    private let initialAssignments: Set<RepositoryID>

    /// - Parameters:
    ///   - includingUnassigned: Whether the repositories without an account
    ///     start checked (the account just signed in).
    init(account: AccountIdentity, includingUnassigned: Bool, app: AppModel) {
        self.account = account
        let choices = app.repositoryChoices(for: account)
        let initial = app.initialRepositorySelection(choices, for: account, includingUnassigned: includingUnassigned)
        initialAssignments = app.initialRepositorySelection(choices, for: account, includingUnassigned: false)
        _selection = State(initialValue: initial)
    }

    var body: some View {
        AccountRepositoriesForm(
            content: AccountRepositoriesContent(
                login: account.login,
                host: friendlyHost(ofEndpoint: account.endpoint),
                repositories: context.app.repositoryChoices(for: account)
            ),
            selection: $selection,
            hasChanges: selection != initialAssignments,
            isSaving: isSaving,
            cancel: { dismissModal() },
            save: save
        )
    }

    private func save() {
        let app = context.app
        let (account, selection) = (account, selection)
        isSaving = true
        Task {
            let saved: Void? = await context.presenter.perform { _ throws(OperationError) in
                try await app.setRepositories(selection, for: account)
            }
            isSaving = false
            if saved != nil {
                dismissModal()
            }
        }
    }
}
