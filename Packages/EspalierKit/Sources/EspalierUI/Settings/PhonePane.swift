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
            message: "It won't show your work any more. To use it again, pair it again.",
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
                            "See your work on your iPhone",
                            description: "Espalier for iPhone shows what's changing in your repositories while you're away: the files, the diffs, and the commits you haven't pushed."
                        ) {
                            Button("Pair iPhone\u{2026}", action: pair)
                                .settingsButton()
                        }
                        SettingsMessageRow { privacy }
                    } else {
                        SettingsMessageRow {
                            SettingsNote("This build of Espalier can't pair with an iPhone.")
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
                        SettingsNote("Closing the window leaves Espalier running, so your iPhone stays current. Your Mac has to be awake, too: while it's asleep, your iPhone shows how things were.")
                    }
                    if isAvailable {
                        SettingsButtonRow {
                            Button("Pair Another iPhone\u{2026}", action: pair)
                                .settingsButton()
                        }
                    }
                }
                SettingsSection("Notifications") {
                    SettingsToggleRow(
                        "When work goes quiet",
                        description: "Changes in a worktree stopped for 10 minutes.",
                        isOn: $preferences.notifiesPhoneWhenQuiet
                    )
                    SettingsToggleRow(
                        "When work needs you",
                        description: "A rebase or merge stopped, checks failed, or a review asked for changes.",
                        isOn: $preferences.notifiesPhoneWhenNeeded
                    )
                    SettingsToggleRow(
                        "Live Activity",
                        description: "What's changing now, on the Lock Screen and in the Dynamic Island.",
                        isOn: $preferences.showsPhoneLiveActivity
                    )
                    SettingsMessageRow {
                        SettingsNote("You don't get notifications while you're using Espalier on this Mac.")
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
        SettingsNote("Everything's encrypted on this Mac, and only your iPhone can read it. The relay that passes it on can't.")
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
            "Hasn't connected yet"
        case .macOffline:
            "Can't reach the relay. Espalier keeps trying."
        }
    }
}
