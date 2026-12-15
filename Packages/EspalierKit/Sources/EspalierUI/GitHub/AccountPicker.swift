// The account pop-up of Clone, Publish, Create, and the question about a
// repository's account: a capsule pop-up of the accounts, each as @login
// with the name under it, under one heading per host (GitHub.com's first,
// then each GitHub Enterprise host's, alphabetically) when they span hosts.
// "Choose an Account…" shows until one is chosen; where no account is a
// choice (Create), None comes first and shows instead. The accounts on one
// host tell themselves apart by login.

import EspalierCore
import GitHubKit
import SwiftUI

/// A capsule pop-up of accounts.
struct AccountPicker: View {
    let accounts: [Account]
    @Binding var selection: AccountIdentity?
    /// Whether the accounts are listed under their hosts, and the title
    /// names the host: for pickers that span hosts.
    var groupsByHost = true
    /// Whether None is a choice: then a nil selection is None, not an
    /// account still to choose.
    var allowsNone = false

    var body: some View {
        CapsulePopUp("Account", selection: $selection, title: title, fitting: fittingTitles) {
            if allowsNone {
                MenuChoice(Self.noneTitle, value: AccountIdentity?.none)
                MenuDivider()
            }
            if groupsByHost {
                for group in groupAccountsForPicker(accounts) {
                    MenuSection(group.title) {
                        for account in group.accounts {
                            choice(account)
                        }
                    }
                }
            } else {
                for account in accounts {
                    choice(account)
                }
            }
        }
    }

    private func choice(_ account: Account) -> MenuChoice {
        MenuChoice("@\(account.login)", value: Optional(account.identity), subtitle: Self.subtitle(account))
    }

    /// The title of no account, where that's a choice.
    static let noneTitle = "None"

    /// The titles the capsule's width fits: every account's, and None's
    /// where it's a choice.
    private var fittingTitles: [String] {
        (allowsNone ? [Self.noneTitle] : []) + accounts.map(Self.title(groupsByHost: groupsByHost))
    }

    /// The chosen account's title; else None, or "Choose an Account…".
    private var title: String {
        guard let selection, let account = accounts.first(where: { $0.identity == selection }) else {
            return allowsNone ? Self.noneTitle : "Choose an Account…"
        }
        return Self.title(groupsByHost: groupsByHost)(account)
    }

    /// The capsule's title for `account`: @login, and the host when the
    /// picker spans hosts.
    static func title(groupsByHost: Bool) -> (Account) -> String {
        { account in groupsByHost ? "@\(account.login) \u{2013} \(account.friendlyEndpoint)" : "@\(account.login)" }
    }

    /// The name under the login, when it isn't the login.
    static func subtitle(_ account: Account) -> String? {
        account.name.isEmpty || account.name == account.login ? nil : account.name
    }
}
