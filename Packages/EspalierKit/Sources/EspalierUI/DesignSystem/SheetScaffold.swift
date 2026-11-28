// The frame Espalier's sheets share: a header (the title in the theme's
// title type and an optional line under it), the content, and the buttons, on the
// cream `background`. Cancel is a secondary capsule, the default button the
// prominent one. `ModalPresenter` shows it in a card on the window's modal
// layer, named by the title for VoiceOver.

import AppKit
import SwiftUI

extension Metrics.Sheet {
    /// Around a sheet's content.
    public static let padding: CGFloat = 24
    /// Between the header, the content, and the buttons.
    public static let spacing: CGFloat = 20
    /// Between the title and the line under it.
    public static let titleSpacing: CGFloat = 4
    /// Between groups inside the content (a field and its label, choices).
    public static let groupSpacing: CGFloat = 8
}

extension Typography {
    /// A title in the theme's title type (`ControlsThemeStyle.Titles`):
    /// display type at `displaySize`, bold, or `system`.
    static func themedTitle(displaySize: CGFloat, system: @autoclosure () -> Font) -> Font {
        switch Theme.current.style.controls.titles {
        case .display: display(size: displaySize)
        case .system: system()
        }
    }

    /// A sheet's, an alert's, or a welcome step's title: display type, 17
    /// bold, or the system's 15 semibold.
    public static var sheetTitle: Font { themedTitle(displaySize: 17, system: sans(.title3, weight: .semibold)) }
    /// The line under a sheet's title (13, secondary text).
    public static var sheetMessage: Font { row }
    /// A label above a field or a group in a sheet (12, semibold, secondary
    /// text).
    public static var fieldLabel: Font { sans(.callout, weight: .semibold) }
    /// Get Started's heading: display type, 34 bold, or the system's 20
    /// semibold, as Home's heading is.
    public static var welcomeTitle: Font { themedTitle(displaySize: 34, system: sans(size: 20, weight: .semibold, relativeTo: .title)) }
}

/// A sheet's header: the title and the line under it.
public struct SheetHeader: View {
    private let title: String
    private let message: String?

    public init(_ title: String, message: String? = nil) {
        self.title = title
        self.message = message
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: Metrics.Sheet.titleSpacing) {
            Text(title)
                .font(Typography.sheetTitle)
                .foregroundStyle(.text)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if let message {
                Text(message)
                    .font(Typography.sheetMessage)
                    .foregroundStyle(.text2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A sheet: its header, the content, and a row of buttons at the bottom
/// right.
///
/// Put `SheetButtons` in the button row for Cancel and a default button,
/// or capsule buttons of your own (`.secondary` for Cancel, `.prominent`
/// for the default, `.quiet` for the rest), with a `Spacer` before any
/// that belong on the left.
public struct SheetScaffold<Content: View, Buttons: View>: View {
    private let title: String
    private let message: String?
    private let width: CGFloat?
    private let content: Content
    private let buttons: Buttons

    /// - Parameters:
    ///   - message: A line under the title, in secondary text.
    ///   - width: The sheet's width; nil sizes it to its content.
    public init(
        _ title: String,
        message: String? = nil,
        width: CGFloat? = Metrics.Sheet.standardWidth,
        @ViewBuilder content: () -> Content,
        @ViewBuilder buttons: () -> Buttons
    ) {
        self.title = title
        self.message = message
        self.width = width
        self.content = content()
        self.buttons = buttons()
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: Metrics.Sheet.spacing) {
            SheetHeader(title, message: message)
            content
            HStack(spacing: Metrics.insetSmall) {
                buttons
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.top, Metrics.grid)
        }
        .padding(Metrics.Sheet.padding)
        .frame(width: width, alignment: .leading)
        .background(Color(espalier: Palette.background))
        .modalTitle(title)
    }
}

/// A sheet's Cancel and default buttons: a spinner on the left while the
/// sheet works, Cancel as a secondary capsule (Escape), and the default
/// button as the prominent one (Return), disabled while the sheet works.
public struct SheetButtons: View {
    private let confirmTitle: String
    private let confirmRole: ButtonRole?
    private let cancelTitle: String
    private let isConfirmDisabled: Bool
    private let confirmHelp: String?
    private let isWorking: Bool
    private let cancel: () -> Void
    private let confirm: () -> Void

    /// - Parameters:
    ///   - confirmRole: The default button's role (destructive for a
    ///     deletion).
    ///   - confirmHelp: The default button's tooltip.
    public init(
        _ confirmTitle: String,
        confirmRole: ButtonRole? = nil,
        cancelTitle: String = "Cancel",
        isConfirmDisabled: Bool = false,
        confirmHelp: String? = nil,
        isWorking: Bool = false,
        cancel: @escaping () -> Void,
        confirm: @escaping () -> Void
    ) {
        self.confirmTitle = confirmTitle
        self.confirmRole = confirmRole
        self.cancelTitle = cancelTitle
        self.isConfirmDisabled = isConfirmDisabled
        self.confirmHelp = confirmHelp
        self.isWorking = isWorking
        self.cancel = cancel
        self.confirm = confirm
    }

    public var body: some View {
        if isWorking {
            ArcProgress(.small)
        }
        Spacer(minLength: 0)
        Button(cancelTitle, role: .cancel, action: cancel)
            .buttonStyle(.secondary)
            .keyboardShortcut(.cancelAction)
        Button(confirmTitle, role: confirmRole, action: confirm)
            .buttonStyle(.prominent)
            .keyboardShortcut(.defaultAction)
            .disabled(isConfirmDisabled || isWorking)
            .tooltip(confirmHelp)
    }
}

/// The button that ends a sheet without acting (Done, Close, Abort): the
/// prominent default button, which Escape and ⌘. press too, as they press
/// an alert's only button.
public struct SheetDismissButton: View {
    private let title: String
    private let action: () -> Void

    public init(_ title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    public var body: some View {
        Button(title, action: action)
            .buttonStyle(.prominent)
            .keyboardShortcut(.defaultAction)
            .background {
                // A button has one shortcut: an unseen twin, which neither
                // clicks nor focus reach, takes Escape.
                Button(title, action: action)
                    .keyboardShortcut(.cancelAction)
                    .opacity(0)
                    .allowsHitTesting(false)
                    .focusable(false)
                    .accessibilityHidden(true)
            }
    }
}

/// A label above a field or a group in a sheet: 12, medium, in secondary
/// text.
public struct FieldLabel: View {
    private let text: String

    public init(_ text: String) {
        self.text = text
    }

    public var body: some View {
        Text(text)
            .font(Typography.fieldLabel)
            .foregroundStyle(.text2)
            .fixedSize(horizontal: false, vertical: true)
    }
}

extension View {
    /// A list inside a sheet: the sheet's background in a card's shape with
    /// a 1-point ring, the list `Metrics.SheetList.inset` in from its top and
    /// bottom, so a row scrolled under an edge is cut at that inset, inside
    /// the ring.
    public func sheetListCard() -> some View {
        let shape = RoundedRectangle(cornerRadius: Metrics.Radius.card, style: .continuous)
        return padding(.vertical, Metrics.SheetList.inset)
            .background(Color(espalier: Palette.background))
            .clipShape(shape)
            .overlay(shape.strokeBorder(.line, lineWidth: 1))
    }
}
