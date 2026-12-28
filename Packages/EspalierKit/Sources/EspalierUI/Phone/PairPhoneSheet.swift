// The sheet that pairs an iPhone (Settings ▸ iPhone ▸ Pair iPhone…): the
// code to scan, then how it went. The sheet stays one size throughout.

import EspalierCore
import SwiftUI

/// Pairs an iPhone. It starts when it shows, and stops when it closes.
struct PairPhoneSheet: View {
    static let id = "pair-iphone"

    let phone: PhoneModel
    @Environment(\.dismissModal) private var dismissModal

    var body: some View {
        PairPhoneContent(
            state: phone.pairing ?? .preparing,
            tryAgain: phone.startPairing,
            close: { dismissModal() }
        )
    }

    static func present(_ model: AppModel, in context: WindowContext) {
        model.phone.startPairing()
        context.modals.presentSheet(id: id, onDismiss: { model.phone.cancelPairing() }) {
            PairPhoneSheet(phone: model.phone)
        }
    }
}

/// The sheet in one state.
struct PairPhoneContent: View {
    let state: PhonePairingState
    var tryAgain: () -> Void = {}
    var close: () -> Void = {}
    @Environment(\.dateTimeFormatting) private var formatting

    var body: some View {
        SheetScaffold("Pair iPhone", message: message, width: Metrics.PairingSheet.width) {
            VStack(spacing: Metrics.insetMedium) {
                content
                    .frame(maxWidth: .infinity)
                    .frame(height: Metrics.PairingSheet.content)
                // Its line stays when it's empty.
                Text(footnote ?? " ")
                    .font(Typography.secondary)
                    .foregroundStyle(.text3)
                    .accessibilityHidden(footnote == nil)
            }
        } buttons: {
            buttons
        }
    }

    /// The line under the title, which stays when it's empty.
    private var message: String {
        switch state {
        case .preparing, .unreachable, .showingCode: "Open Espalier on your iPhone and scan this code."
        case .finishing: "Connecting to your iPhone\u{2026}"
        case .paired, .expired, .failed: " "
        }
    }

    private var footnote: String? {
        guard case .showingCode(_, let expires) = state else {
            return nil
        }
        return "Single-use code. Expires at \(RelativeTime.format(expires, pattern: formatting.timeFormat.rawValue, timeZone: .current))."
    }

    @ViewBuilder
    private var content: some View {
        switch state {
        case .preparing, .finishing:
            DelayedProgressView()
        case .showingCode(let url, _):
            PairingCodeView(url: url)
        case .unreachable:
            CenteredMessage("Can't reach relay server", systemImage: "wifi.slash", description: "Check your internet connection. Espalier will keep trying.")
        case .paired(let name):
            CenteredMessage(
                "\(name) Paired",
                systemImage: "checkmark",
                description: "Your repositories and changes will now sync to this iPhone.",
                tint: Color(espalier: Palette.success)
            )
        case .expired:
            CenteredMessage("Code expired", systemImage: "clock", description: "Generate a new code when you're ready to pair.")
        case .failed:
            CenteredMessage(
                "Couldn't pair your iPhone",
                systemImage: "exclamationmark.triangle",
                description: "Generate a new code to try again.",
                tint: Color(espalier: Palette.warningMark)
            )
        }
    }

    @ViewBuilder
    private var buttons: some View {
        switch state {
        case .showingCode(let url, _):
            CopyButton(url.absoluteString) { systemImage in
                Label("Copy Link", systemImage: systemImage)
            }
            .buttonStyle(.quiet)
            Spacer(minLength: 0)
            cancel
        case .preparing, .unreachable, .finishing:
            Spacer(minLength: 0)
            cancel
        case .paired:
            Spacer(minLength: 0)
            SheetDismissButton("Done", action: close)
        case .expired, .failed:
            SheetButtons("New Code", cancel: close, confirm: tryAgain)
        }
    }

    private var cancel: some View {
        Button("Cancel", role: .cancel, action: close)
            .buttonStyle(.secondary)
            .keyboardShortcut(.cancelAction)
    }
}
