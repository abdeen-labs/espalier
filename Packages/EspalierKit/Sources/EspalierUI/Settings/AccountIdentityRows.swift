// One account's commit name and email in Settings ▸ Git, while commits take
// them from each repository's account: a heading naming the account, then
// the author form's rows. The name and the email (one of the account's
// addresses, or another) are saved as they're committed: picked, Return
// pressed, or the field left. An empty field reverts, and a value git
// wouldn't take stays in the field with its problem, unsaved. A signed-out
// account has no addresses to offer, so its email is a field alone.

import EspalierCore
import EspalierSupport
import GitHubKit
import SwiftUI

/// An account's heading and its name and email rows.
struct AccountIdentityRows: View {
    private let identity: AccountCommitIdentity
    /// The account while it's signed in.
    private let account: Account?
    /// Whether the heading names the host: accounts are on several.
    private let showsHost: Bool
    /// Saves an edit of the name, the email, or both; false when the result
    /// isn't one git takes.
    private let save: (_ name: String?, _ email: String?) -> Bool

    @State private var name: String
    @State private var emailSelection: GitAuthorEmailSelection
    @State private var otherEmail: String
    @Environment(\.motion) private var motion

    init(
        identity: AccountCommitIdentity,
        account: Account?,
        showsHost: Bool,
        save: @escaping (_ name: String?, _ email: String?) -> Bool
    ) {
        self.identity = identity
        self.account = account
        self.showsHost = showsHost
        self.save = save
        _name = State(initialValue: identity.name)
        _otherEmail = State(initialValue: identity.email)
        _emailSelection = State(initialValue: Self.selection(showing: identity.email, account: account))
    }

    var body: some View {
        Text(heading)
            .font(Typography.rowTitle)
            .foregroundStyle(.text2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, Metrics.insetSmall)
            .padding(.bottom, Metrics.grid)
            .accessibilityAddTraits(.isHeader)
            // The identity changed elsewhere (the account's profile, the
            // composer's Update Email): the fields show it.
            .onChange(of: identity) { _, identity in
                name = identity.name
                otherEmail = identity.email
                emailSelection = Self.selection(showing: identity.email, account: account)
            }
            .onDisappear {
                commit(.name)
                commit(.email)
            }
        GitAuthorForm(
            name: $name,
            namePrompt: account?.friendlyName ?? "Name",
            nameProblem: name.isEmpty ? nil : commitIdentityNameProblem(name),
            emailSelection: selection,
            otherEmail: $otherEmail,
            emailChoices: emailChoices,
            attribution: attribution,
            layout: .settings,
            describesEmail: false,
            onCommit: commit
        )
    }

    /// "@login", with the host when accounts are on several, and whether
    /// it's signed out.
    private var heading: String {
        var heading = "@\(identity.login)"
        if showsHost {
            heading += " on \(friendlyHost(ofEndpoint: identity.endpoint))"
        }
        if account == nil {
            heading += ", signed out"
        }
        return heading
    }

    /// The account's addresses the pop-up offers.
    private var emailChoices: [GitAuthorEmailChoice] {
        account.map { gitAuthorEmailChoices(for: [$0]) } ?? []
    }

    /// Whether the email field shows: for Other, or alone.
    private var showsEmailField: Bool {
        emailChoices.isEmpty || emailSelection == .other
    }

    /// Under a typed address, its problem, or whether commits with it are
    /// attributed to the account.
    private var attribution: GitEmailAttribution? {
        guard showsEmailField, let account else {
            return nil
        }
        return gitEmailAttribution(otherEmail, accounts: [account])
    }

    private var selection: Binding<GitAuthorEmailSelection> {
        Binding {
            emailSelection
        } set: { choice in
            // Other's field grows in over 0.22 s and leaves over 0.15 s,
            // the rows below moving with it.
            let showsField = choice == .other
            if showsField == (emailSelection == .other) {
                emailSelection = choice
            } else {
                withMotion(motion, showsField ? Motion.arrive : Motion.leave) {
                    emailSelection = choice
                }
            }
            if case .account(let email) = choice {
                otherEmail = email
                _ = save(nil, email)
            }
        }
    }

    private func commit(_ field: GitAuthorForm.Field) {
        switch field {
        case .name:
            guard !JSCompat.strictEquals(name, identity.name) else {
                return
            }
            guard !name.isEmpty else {
                name = identity.name
                return
            }
            _ = save(name, nil)
        case .email:
            guard showsEmailField else {
                return
            }
            let typed = JSCompat.trim(otherEmail)
            guard !typed.isEmpty else {
                otherEmail = identity.email
                return
            }
            if !JSCompat.strictEquals(typed, otherEmail) {
                otherEmail = typed
            }
            guard !JSCompat.strictEquals(typed, identity.email) else {
                return
            }
            if !save(nil, typed) {
                otherEmail = identity.email
            }
        }
    }

    /// The pop-up's choice for `email`: the account's address it is, else
    /// Other.
    private static func selection(showing email: String, account: Account?) -> GitAuthorEmailSelection {
        .showing(email, choices: account.map { gitAuthorEmailChoices(for: [$0]) } ?? [])
    }
}
