// Repository Settings' Git Config pane, a form: use the global config, or a
// local one with its own name and email (`GitAuthorForm`); the global
// values show, dimmed, while the global config is in use. The email offers
// the repository's account's addresses and Other, with the attribution
// check under Other. While the repository commits as its account (Settings
// ▸ Git), a line says the name and email here aren't the ones it uses.

import EspalierCore
import GitHubKit
import GitKit
import SwiftUI

/// The Git Config pane.
struct GitConfigPane: View {
    @Bindable var model: RepositorySettingsModel
    @Environment(\.motion) private var motion

    var body: some View {
        Form {
            if let login = accountIdentityLogin {
                FieldMessage(
                    "This repository commits with @\(login)'s name and email, not the ones here. Change that in Settings \u{25B8} Git.",
                    kind: .note
                )
            }
            LabeledContent("For this repository") {
                RadioList(
                    "For this repository",
                    selection: $model.gitConfigLocation,
                    choices: GitConfigLocation.allCases.map { ChoiceListItem($0.title, value: $0) }
                )
            }
            if model.gitConfigLocation == .global {
                let name = model.gitAuthor?.globalName ?? ""
                let email = model.gitAuthor?.globalEmail ?? ""
                GitAuthorForm(
                    name: .constant(name),
                    emailSelection: .constant(.showing(email, choices: model.authorEmailChoices)),
                    otherEmail: .constant(email),
                    emailChoices: model.authorEmailChoices
                )
                .disabled(true)
            } else {
                GitAuthorForm(
                    name: $model.authorName,
                    nameProblem: model.authorNameProblem,
                    emailSelection: Binding {
                        model.authorEmailSelection
                    } set: { selection in
                        // Other's field grows in over 0.22 s and leaves
                        // over 0.15 s, the rows below moving with it.
                        let showsField = selection == .other
                        guard showsField != (model.authorEmailSelection == .other) else {
                            model.selectAuthorEmail(selection)
                            return
                        }
                        withMotion(motion, showsField ? Motion.arrive : Motion.leave) {
                            model.selectAuthorEmail(selection)
                        }
                    },
                    otherEmail: $model.authorEmail,
                    emailChoices: model.authorEmailChoices,
                    attribution: model.authorEmailAttribution
                )
            }
        }
        .formStyle(.columns)
        .disabled(!model.isLoaded)
    }

    /// The login of the account whose name and email the repository commits
    /// with, when it commits as its account.
    private var accountIdentityLogin: String? {
        guard model.app.commitIdentities.source(for: model.repository.record) != .gitConfiguration else {
            return nil
        }
        return model.repository.record.accountLogin
    }
}
