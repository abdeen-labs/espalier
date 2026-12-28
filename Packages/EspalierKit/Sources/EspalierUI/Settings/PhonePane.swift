// Settings ▸ iPhone: pairs an iPhone (`PairPhoneSheet`), lists the paired
// ones with whether they're connected and Unpair…, and says what they're
// notified of. Without a relay in this build, it says so.

import EspalierCore
import EspalierLink
import SwiftUI

/// Settings ▸ iPhone.
public struct PhonePane: View {
    private let model: AppModel
    @Environment(WindowContext.self) private var context: WindowContext?

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        PhoneForm(
            preferences: model.preferences,
            phones: model.phone.phones,
            isAvailable: model.phone.isAvailable,
            pair: {
                if let context {
                    PairPhoneSheet.present(model, in: context)
                }
            },
            unpair: { phone in
                guard let context else {
                    return
                }
                Task {
                    if await context.modals.alert(Self.confirmation(phone)).buttonIndex == 0 {
                        model.phone.unpair(phone.id)
                    }
                }
            }
        )
    }

    static func confirmation(_ phone: PairedPhone) -> AlertContent {
        AlertContent(
            title: "Unpair \u{201C}\(phone.name)\u{201D}?",
            message: "This iPhone will stop receiving updates from your Mac. You can pair it again anytime.",
            buttons: [AlertContent.Button("Unpair", role: .destructive), AlertContent.Button("Cancel", role: .cancel)]
        )
    }
}

/// The pane's content.
struct PhoneForm: View {
    @Bindable var preferences: Preferences
    let phones: [PairedPhone]
    let isAvailable: Bool
    var now: Date?
    var pair: () -> Void = {}
    var unpair: (PairedPhone) -> Void = { _ in }

    var body: some View {
        SettingsPage {
            if phones.isEmpty {
                SettingsSection {
                    if isAvailable {
                        SettingsRow(
                            "Pair with Espalier for iPhone",
                            description: "Check changed files, diffs, and unpushed commits from your iPhone while you're away from your Mac."
                        ) {
                            Button("Pair iPhone\u{2026}", action: pair)
                                .settingsButton()
                        }
                        SettingsMessageRow { privacy }
                    } else {
                        SettingsMessageRow {
                            SettingsNote("iPhone pairing isn't available in this build of Espalier.")
                        }
                    }
                }
                .settingsTransition()
            } else {
                SettingsSection("Paired iPhones") {
                    ForEach(phones) { phone in
                        PairedPhoneRow(phone: phone, now: now) {
                            unpair(phone)
                        }
                        .settingsTransition()
                    }
                    SettingsMessageRow {
                        SettingsNote("Closing the window keeps Espalier running in the background so your iPhone stays up to date. Your Mac must be awake for live updates; while it's asleep, your iPhone shows the last snapshot.")
                    }
                    SettingsMessageRow {
                        SettingsNote("Pairings inactive for 30 days are automatically removed, along with any cached data on the relay.")
                    }
                    KeepRunningRow(preferences: preferences)
                    if isAvailable {
                        SettingsButtonRow {
                            Button("Pair Another iPhone\u{2026}", action: pair)
                                .settingsButton()
                        }
                    }
                }
                SettingsSection("Notifications") {
                    SettingsToggleRow(
                        "When changes stop",
                        description: "Notify when a worktree has had no changes for 10 minutes.",
                        isOn: $preferences.notifiesPhoneWhenQuiet
                    )
                    SettingsToggleRow(
                        "When work needs you",
                        description: "Notify when a rebase or merge stops, checks fail, or a review requests changes.",
                        isOn: $preferences.notifiesPhoneWhenNeeded
                    )
                    SettingsToggleRow(
                        "Live Activity",
                        description: "Show active changes on the Lock Screen and in the Dynamic Island.",
                        isOn: $preferences.showsPhoneLiveActivity
                    )
                    SettingsMessageRow {
                        SettingsNote("Notifications are paused while you're actively using Espalier on this Mac.")
                    }
                }
                .settingsTransition()
                SettingsSection("Privacy") {
                    SettingsMessageRow { privacy }
                }
                .settingsTransition()
            }
        }
        .motion(Motion.arrive, value: phones.map(\.id))
    }

    private var privacy: some View {
        SettingsNote("All data is end-to-end encrypted on this Mac so only your paired iPhone can read it. The relay server can't read your code or notifications.")
    }
}

/// A paired iPhone: its name, whether it's connected, and Unpair….
private struct PairedPhoneRow: View {
    let phone: PairedPhone
    let now: Date?
    let unpair: () -> Void
    @Environment(\.dateTimeFormatting) private var formatting

    var body: some View {
        // "5 minutes ago" keeps up with the clock.
        TimelineView(.everyMinute) { timeline in
            SettingsRow(phone.name, description: status(at: now ?? timeline.date)) {
                Button("Unpair\u{2026}", action: unpair)
                    .settingsButton()
            }
        }
    }

    private func status(at now: Date) -> String {
        switch phone.status {
        case .connected:
            "Connected"
        case .away(let lastSeen?):
            "Last seen \(RelativeTime.describe(lastSeen, now: now, formatting: formatting))"
        case .away(nil):
            "Not connected yet"
        case .macOffline:
            "Can't reach relay server. Retrying\u{2026}"
        }
    }
}
