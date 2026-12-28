// Settings ▸ Advanced: the menu bar item and running in the background,
// background updates, the Move to Applications prompt's
// setting, and the command line tool and logs, which go through the window's
// actions.

import EspalierCore
import GitKit
import SwiftUI

/// Settings ▸ Advanced.
public struct AdvancedPane: View {
    private let model: AppModel?
    @Environment(WindowContext.self) private var context: WindowContext?

    public init(model: AppModel?) {
        self.model = model
    }

    public var body: some View {
        if let model {
            AdvancedForm(preferences: model.preferences, actions: context?.actions)
        } else {
            SettingsPanePlaceholder(tab: .advanced)
        }
    }
}

/// The Advanced pane: the Applications folder prompt, running in the
/// background, background updates, and the command line tool and logs.
struct AdvancedForm: View {
    @Bindable var preferences: Preferences
    /// The Settings window's actions: the command line tool and the logs.
    let actions: WindowActions?
    var loginItem = LoginItem.shared

    var body: some View {
        SettingsPage {
            SettingsSection("General") {
                SettingsToggleRow(
                    "Ask to move Espalier to the Applications folder",
                    description: "When Espalier opens from somewhere else, like Downloads.",
                    isOn: $preferences.askToMoveToApplicationsFolder
                )
            }

            SettingsSection("Running in the background") {
                SettingsToggleRow(
                    "Show Espalier in the menu bar",
                    description: "See what's changing without opening the window. While no window is open, Espalier leaves the Dock.",
                    isOn: $preferences.showsMenuBarItem
                )
                KeepRunningRow(preferences: preferences)
                LoginItemRow(loginItem: loginItem)
            }

            SettingsSection("Background updates") {
                SettingsToggleRow(
                    "Show status icons in the repository list",
                    description: "The icons show which repositories have local or remote changes, so repositories that aren't selected are fetched now and then. Turning this off doesn't stop fetching the selected repository, and may help with many repositories.",
                    isOn: $preferences.repositoryIndicatorsEnabled
                )
            }

            SettingsSection("Tools") {
                SettingsRow("Command line tool", description: "Open and clone repositories from Terminal with the espalier command.") {
                    actionButton(ActionKind.installCommandLineTool.title, .installCommandLineTool)
                }
                SettingsRow("Logs", description: "Saves this session's log to a file, for bug reports.") {
                    actionButton(ActionKind.showLogsInFinder.title, .showLogsInFinder)
                }
            }
        }
    }

    private func actionButton(_ title: String, _ action: ActionID) -> some View {
        Button(title) {
            actions?.perform(action)
        }
        .settingsButton()
        .disabled(!(actions?.canPerform(action) ?? false))
    }
}

/// Whether Espalier keeps running after Command-Q, here and in Settings ▸
/// iPhone.
struct KeepRunningRow: View {
    @Bindable var preferences: Preferences

    var body: some View {
        SettingsToggleRow(
            "Keep running after you quit",
            description: preferences.showsMenuBarItem
                ? "\u{2318}Q closes the window and Espalier keeps running. To quit completely, choose Quit Espalier in the menu bar."
                : "\u{2318}Q closes the window and Espalier keeps running. To quit completely, choose Quit from its Dock icon once the window is closed.",
            isOn: $preferences.keepsRunningAfterQuit
        )
    }
}

/// Whether Espalier opens at login, and what to do when macOS needs the
/// user to allow it.
private struct LoginItemRow: View {
    @Bindable var loginItem: LoginItem

    var body: some View {
        SettingsRow("Open at login", description: "Espalier opens in the background, without a window.", labelsControl: true) {
            Toggle("Open at login", isOn: $loginItem.isOn)
                .toggleStyle(.capsuleSwitch)
                .labelsHidden()
        } footer: {
            if loginItem.status == .needsApproval {
                HStack(spacing: Metrics.insetSmall) {
                    SettingsNote("Allow Espalier in System Settings \u{25B8} General \u{25B8} Login Items.")
                    Button("Open Login Items\u{2026}") {
                        loginItem.openSystemSettings()
                    }
                    .settingsButton()
                }
            } else if loginItem.hasFailed {
                SettingsNote("macOS couldn\u{2019}t change this. Try again.")
            }
        }
        .onAppear {
            loginItem.refresh()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            loginItem.refresh()
        }
    }
}
