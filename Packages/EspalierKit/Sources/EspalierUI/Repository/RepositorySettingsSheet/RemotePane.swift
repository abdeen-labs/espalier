// Repository Settings' Remotes pane: the user's remotes, the current one
// first, each with its URL to edit and a button that takes it off the list;
// Add Remote, which adds a row with a name and a URL to fill in; and the
// repository's account: None, the one it has when that isn't signed in
// (listed, not to choose again), and for a GitHub repository the accounts
// signed in to its server, or without one every signed-in account under its
// host, each named with its host. A remote on another GitHub server with
// several accounts signed in has a pop-up for the one its remotes there
// use, and SSH remotes a field for the key they use. Without a remote, Publish and Add Remote,
// then the account. Nothing changes in the repository until Save.

import EspalierCore
import EspalierSupport
import GitHubKit
import GitKit
import SwiftUI

/// The repository's account, as the Remotes pane shows it.
struct RemotePaneAccount {
    /// The accounts to choose from: those signed in to a GitHub
    /// repository's server, or every signed-in account, by host, for a
    /// repository without one.
    let accounts: [Account]
    /// The repository's account, when it isn't signed in.
    let signedOut: AccountIdentity?
    /// Whether the repository has a GitHub repository, whose server the
    /// accounts are on. Without one, each account is named with its host.
    var isOnGitHub = true
    /// Whether the repository commits with its account's name and email
    /// (Settings ▸ Git's Each Account).
    var commitsAsAccount = false
    /// The account chosen (nil: none).
    @Binding var selection: AccountIdentity?
}

/// Another GitHub server the repository has remotes on, and the accounts
/// they can use.
struct RemoteServerAccounts: Identifiable {
    /// The server's API endpoint.
    let endpoint: String
    /// The accounts signed in to the server.
    let accounts: [Account]
    /// The account chosen for the remotes there, when it isn't signed in.
    let signedOut: AccountIdentity?

    var id: String {
        endpoint
    }
}

/// The SSH key the remotes use, as the Remotes pane shows it.
struct RemotePaneSSHKey {
    /// The key's path, empty for ssh's own choice.
    @Binding var path: String
    /// The repository's own ssh command, when it isn't one that chooses a
    /// key: a key chosen replaces it.
    var otherCommand: String?
}

/// The Remotes pane.
struct RemotePane: View {
    /// The remotes, and those being added.
    @Binding var remotes: [RemoteDraft]
    /// Whether a remote of the repository's was taken off the list.
    var hasRemovedRemotes = false
    /// What about the remotes stops Save.
    var problem: String?
    var account: RemotePaneAccount?
    /// The other GitHub servers whose account is the user's to choose.
    var servers: [RemoteServerAccounts] = []
    /// The account chosen for the remotes on a server's endpoint (nil: git
    /// asks).
    var serverAccount: (String) -> Binding<AccountIdentity?> = { _ in .constant(nil) }
    /// The SSH key, shown for SSH remotes.
    var sshKey: RemotePaneSSHKey?
    var add: () -> Void = {}
    var remove: (RemoteDraft.ID) -> Void = { _ in }
    var publish: () -> Void = {}

    var body: some View {
        if remotes.isEmpty, !hasRemovedRemotes {
            VStack(spacing: 0) {
                SheetCallToAction(systemImage: "icloud.and.arrow.up", message: "Publish your repository to GitHub, or add a remote it already has elsewhere.") {
                    HStack(spacing: Metrics.insetSmall) {
                        Button("Publish", action: publish)
                            .buttonStyle(.quiet)
                        Button("Add Remote", action: add)
                            .buttonStyle(.quiet)
                    }
                }
                if let account {
                    Form {
                        accountRows(account)
                    }
                    .formStyle(.columns)
                }
            }
        } else {
            Form {
                // The labels in the form's column; the fields are capsules.
                ForEach($remotes) { $remote in
                    LabeledContent(remote.isNew ? "New Remote" : remote.name) {
                        HStack(spacing: Metrics.insetSmall) {
                            if remote.isNew {
                                TextField("Name", text: $remote.name, prompt: Text("Name").fieldPrompt())
                                    .labelsHidden()
                                    .autocorrectionDisabled(true)
                                    .frame(width: Metrics.RemotesPane.nameWidth)
                            }
                            TextField(remote.isNew ? "URL" : "Remote Repository (\(remote.name)) URL", text: $remote.url, prompt: Text("Remote URL").fieldPrompt())
                                .labelsHidden()
                                .autocorrectionDisabled(true)
                            Button {
                                remove(remote.id)
                            } label: {
                                Label(remote.isNew ? "Remove New Remote" : "Remove \(remote.name)", systemImage: "minus.circle")
                            }
                            .buttonStyle(.icon)
                            .tooltip(remote.isNew ? "Remove" : "Remove \(remote.name)")
                        }
                    }
                }
                LabeledContent("") {
                    Button("Add Remote", systemImage: "plus", action: add)
                        .buttonStyle(.quiet)
                        .controlSize(.small)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if let problem {
                    FieldMessage(problem, kind: .error)
                }
                if hasRemovedRemotes {
                    FieldMessage("Removing a remote also removes its remote branches from this repository. Your local branches and commits stay.", kind: .note)
                }
                if let account {
                    accountRows(account)
                }
                ForEach(servers) { server in
                    serverRows(server)
                }
                if let sshKey {
                    sshKeyRows(sshKey)
                }
            }
            .formStyle(.columns)
            .textFieldStyle(.capsule)
        }
    }

    /// The account's pop-up, and what the account is for.
    @ViewBuilder
    private func accountRows(_ account: RemotePaneAccount) -> some View {
        LabeledContent("Account") {
            CapsulePopUp("Account", selection: account.$selection, title: accountTitle(account)) {
                MenuChoice("None", value: AccountIdentity?.none)
                if let signedOut = account.signedOut {
                    MenuChoice("\(name(signedOut, in: account)) (Signed Out)", value: Optional(signedOut))
                        .disabled(true)
                }
                if account.isOnGitHub {
                    for choice in account.accounts {
                        accountChoice(choice)
                    }
                } else {
                    for group in groupAccountsForPicker(account.accounts) {
                        MenuSection(group.title) {
                            for choice in group.accounts {
                                accountChoice(choice)
                            }
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        FieldMessage(
            "\(account.isOnGitHub ? "The account for GitHub's API and HTTPS Git." : "The account to publish with.") "
                + (account.commitsAsAccount ? "Your commits here use its name and email." : "Your commits' author doesn't change."),
            kind: .note
        )
    }

    /// The SSH key's path, and what it's for.
    @ViewBuilder
    private func sshKeyRows(_ key: RemotePaneSSHKey) -> some View {
        FolderField(label: "SSH Key", path: key.$path, prompt: "Default") {
            FolderChooser.chooseSSHKey { key.path = RepositoryRowContent.abbreviatedPath($0) }
        }
        .autocorrectionDisabled(true)
        FieldMessage(
            key.otherCommand.map { "This repository uses its own SSH command, \u{201C}\($0)\u{201D}. A key you choose replaces it." }
                ?? "The private key for this repository's SSH remotes. Leave it empty to use your default keys.",
            kind: .note
        )
    }

    /// The pop-up of the account the remotes on another server use.
    @ViewBuilder
    private func serverRows(_ server: RemoteServerAccounts) -> some View {
        let host = friendlyHost(ofEndpoint: server.endpoint)
        let selection = serverAccount(server.endpoint)
        LabeledContent("On \(host)") {
            CapsulePopUp("Account on \(host)", selection: selection, title: serverTitle(server, selection.wrappedValue)) {
                MenuChoice("Ask Next Time", value: AccountIdentity?.none)
                if let signedOut = server.signedOut {
                    MenuChoice("@\(signedOut.login) (Signed Out)", value: Optional(signedOut))
                        .disabled(true)
                }
                for choice in server.accounts {
                    accountChoice(choice)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func serverTitle(_ server: RemoteServerAccounts, _ selection: AccountIdentity?) -> String {
        guard let selection else {
            return "Ask Next Time"
        }
        return server.accounts.contains { $0.identity == selection } ? "@\(selection.login)" : "@\(selection.login) (Signed Out)"
    }

    private func accountChoice(_ account: Account) -> MenuChoice {
        MenuChoice("@\(account.login)", value: Optional(account.identity), subtitle: AccountPicker.subtitle(account))
    }

    /// An account as the pop-up's title names it: @login, with its host
    /// for a repository without a GitHub repository.
    private func name(_ identity: AccountIdentity, in account: RemotePaneAccount) -> String {
        account.isOnGitHub ? "@\(identity.login)" : "@\(identity.login) \u{2013} \(friendlyHost(ofEndpoint: identity.endpoint))"
    }

    /// The pop-up's title: the account chosen, "(Signed Out)" when it isn't
    /// signed in, or None.
    private func accountTitle(_ account: RemotePaneAccount) -> String {
        guard let selection = account.selection else {
            return "None"
        }
        guard let chosen = account.accounts.first(where: { $0.identity == selection }) else {
            return "\(name(selection, in: account)) (Signed Out)"
        }
        return AccountPicker.title(groupsByHost: !account.isOnGitHub)(chosen)
    }
}

extension Metrics {
    /// Repository Settings' Remotes pane.
    public enum RemotesPane {
        /// A new remote's name field.
        public static let nameWidth: CGFloat = 120
    }
}
