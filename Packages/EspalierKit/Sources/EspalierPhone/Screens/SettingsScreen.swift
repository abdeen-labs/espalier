// Settings: the Mac, notifications, the look, and what the app is made of.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

struct SettingsScreen: View {
    @Bindable var model: PhoneModel
    let link: LinkModel
    @Environment(\.theme) private var theme
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                section("Mac") { mac }
                section("Notifications") { notifications }
                section("Appearance") { appearance }
                section("About") { about }
            }
            .padding(.horizontal, 14)
            .padding(.bottom, 32)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            TopBar {
                _ = model.path.popLast()
            } middle: {
                ScreenTitle("Settings")
            } trailing: {
                EmptyView()
            }
        }
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
        .task { await model.push.refresh() }
    }

    private func section(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(PhoneFonts.text(15, .bold, relativeTo: .subheadline))
                .foregroundStyle(theme.text2)
                .padding(EdgeInsets(top: 20, leading: 6, bottom: 9, trailing: 6))
                .accessibilityAddTraits(.isHeader)
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
                .card()
        }
    }

    private var mac: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                Text(link.pairing.peerName)
                    .font(PhoneFonts.text(18.5, .bold, relativeTo: .headline))
                    .foregroundStyle(theme.text)
                Text("Paired \(link.pairing.pairedAt.formatted(.dateTime.month(.wide).day().year()))")
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { macButtons }
                VStack(alignment: .leading, spacing: 10) { macButtons }
            }
        }
        .padding(17)
    }

    @ViewBuilder
    private var macButtons: some View {
        Button("Unpair") { model.question = .unpair(macName: link.pairing.peerName) }
            .buttonStyle(.quietCapsule)
        Button("Pair Another Mac") { model.path.append(.pair) }
            .buttonStyle(.quietCapsule)
    }

    private var notifications: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                Text(model.push.permission == .allowed ? "On" : "Off")
                    .font(PhoneFonts.text(17, .semibold))
                    .foregroundStyle(theme.text)
                Text(model.push.permission == .allowed
                    ? "Notifications are active. Choose which alerts to send in Espalier Settings \u{25B8} iPhone on your Mac."
                    : "Enable notifications to get alerts when work pauses or needs attention.")
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
            switch model.push.permission {
            case .undecided:
                Button("Turn On Notifications") { Task { await model.push.ask() } }
                    .buttonStyle(.quietCapsule)
            case .denied, .allowed:
                Button("Open iPhone Settings") {
                    if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                        openURL(url)
                    }
                }
                .buttonStyle(.quietCapsule)
            case nil:
                EmptyView()
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(17)
    }

    private var appearance: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 7) {
                pickerTitle("Palette", model.look.palette.title)
                SwatchPicker(label: "Palette", values: PhonePalette.allCases, selection: $model.look.palette, title: \.title, fill: { Theme.swatch($0) })
            }
            VStack(alignment: .leading, spacing: 7) {
                pickerTitle("Background", model.look.background.title)
                SwatchPicker(label: "Background", values: BackgroundTint.allCases, selection: $model.look.background, title: \.title, fill: { Theme.swatch($0) })
            }
        }
        .padding(EdgeInsets(top: 15, leading: 17, bottom: 12, trailing: 17))
    }

    private func pickerTitle(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title)
                .font(PhoneFonts.text(17, .semibold))
                .foregroundStyle(theme.text)
            Text(value)
                .font(PhoneFonts.text(15, relativeTo: .subheadline))
                .foregroundStyle(theme.text2)
                .contentTransition(.opacity)
        }
        .accessibilityHidden(true)
    }

    private var about: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Version")
                    .foregroundStyle(theme.text)
                Spacer()
                Text(Self.version)
                    .foregroundStyle(theme.text2)
                    .textSelection(.enabled)
            }
            .padding(.horizontal, 17)
            .padding(.vertical, 13)
            .accessibilityElement(children: .combine)
            Button {
                model.path.append(.licenses)
            } label: {
                HStack {
                    Text("Font Licenses")
                        .foregroundStyle(theme.text)
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.system(size: 13, weight: .bold))
                        .foregroundStyle(theme.text3)
                }
                .padding(.horizontal, 17)
                .padding(.vertical, 13)
            }
            .buttonStyle(RowButtonStyle())
        }
        .font(PhoneFonts.text(17, .medium))
        .padding(.vertical, 4)
        .clipShape(.rect(cornerRadius: 24, style: .continuous))
    }

    private static var version: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "?"
        let build = info?["CFBundleVersion"] as? String ?? "?"
        return "\(version) (\(build))"
    }
}

/// A screen's name in the top bar.
struct ScreenTitle: View {
    private let title: String
    @Environment(\.theme) private var theme

    init(_ title: String) {
        self.title = title
    }

    var body: some View {
        Text(title)
            .font(PhoneFonts.text(18.5, .bold, relativeTo: .headline))
            .foregroundStyle(theme.text)
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
            .accessibilityAddTraits(.isHeader)
    }
}

/// The fonts' licenses, as they ship with them.
struct LicensesScreen: View {
    let model: PhoneModel
    @Environment(\.theme) private var theme

    private static let fonts = [("Allo", "allo"), ("Maple Mono", "maple-mono")]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Self.fonts, id: \.0) { name, folder in
                    Text(name)
                        .font(PhoneFonts.text(20, .heavy, relativeTo: .title3))
                        .foregroundStyle(theme.text)
                        .padding(EdgeInsets(top: 20, leading: 6, bottom: 9, trailing: 6))
                        .accessibilityAddTraits(.isHeader)
                    Text(Self.license(folder))
                        .font(PhoneFonts.text(14, relativeTo: .footnote))
                        .foregroundStyle(theme.text2)
                        .textSelection(.enabled)
                        .padding(17)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .card()
                }
            }
            .padding(.horizontal, 14)
            .padding(.bottom, 32)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            TopBar {
                _ = model.path.popLast()
            } middle: {
                ScreenTitle("Font Licenses")
            } trailing: {
                EmptyView()
            }
        }
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
    }

    /// A license's text, its paragraphs unwrapped from their fixed width.
    private static func license(_ folder: String) -> String {
        guard let file = PhoneFonts.directory?.appending(components: folder, "OFL.txt"), let text = try? String(contentsOf: file, encoding: .utf8) else {
            return "SIL Open Font License 1.1"
        }
        return text.replacingOccurrences(of: "\r\n", with: "\n")
            .components(separatedBy: "\n\n")
            .map { paragraph in
                paragraph.split(separator: "\n").joined(separator: " ")
                    .replacingOccurrences(of: #"-{5,}"#, with: "", options: .regularExpression)
                    .trimmingCharacters(in: .whitespaces)
            }
            .filter { !$0.isEmpty }
            .joined(separator: "\n\n")
    }
}
#endif
