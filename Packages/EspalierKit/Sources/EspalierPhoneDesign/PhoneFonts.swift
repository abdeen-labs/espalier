// Espalier's faces on the iPhone: Allo for text and Maple Mono for code, the
// files EspalierUI bundles. They're registered for the process before one is
// first made; the widgets also name them in their Info.plist, as the system
// draws what a widget made.

import CoreText
import Foundation
import os
import Synchronization
import SwiftUI

nonisolated private let logger = Logger(subsystem: "dev.abdeen.espalier.ios", category: "fonts")

nonisolated public enum PhoneFonts {
    /// The bundled fonts' folder, with each family's license.
    public static var directory: URL? {
        Bundle.module.url(forResource: "Fonts", withExtension: nil)
    }

    public static func register() {
        _ = registration
    }

    private static let registration: Void = {
        guard let directory else {
            logger.error("The bundled fonts are missing")
            return
        }
        let files = (FileManager.default.enumerator(at: directory, includingPropertiesForKeys: nil)?.allObjects as? [URL] ?? [])
            .filter { $0.pathExtension == "ttf" }
        for file in files {
            var error: Unmanaged<CFError>?
            if !CTFontManagerRegisterFontsForURL(file as CFURL, .process, &error) {
                let failure = error?.takeRetainedValue()
                if let failure, CFErrorGetCode(failure) != CTFontManagerError.alreadyRegistered.rawValue {
                    logger.error("Couldn't register \(file.lastPathComponent, privacy: .public): \(String(describing: failure), privacy: .public)")
                }
            }
        }
    }()

    /// Allo's weights, by the names of its instances. Regular is a little
    /// heavier than Allo's own, which is thin at the sizes of small text: its
    /// name has its weight, 450, on the font's axis in hexadecimal.
    public enum Weight: Int, Sendable {
        case regular = 450, medium = 500, semibold = 600, bold = 700, heavy = 800

        var name: String {
            switch self {
            case .regular: "AlloVariable-Regular_wght1C20000"
            case .medium: "AlloVariable-Medium"
            case .semibold: "AlloVariable-SemiBold"
            case .bold: "AlloVariable-Bold"
            case .heavy: "AlloVariable-ExtraBold"
            }
        }
    }

    /// Allo at `size`, growing with the user's text size as `style` does.
    public static func text(_ size: CGFloat, _ weight: Weight = .regular, relativeTo style: Font.TextStyle = .body) -> Font {
        register()
        return .custom(weight.name, size: size, relativeTo: style)
    }

    /// Maple Mono at `size`, as Core Text draws it: characters never join.
    public static func code(size: CGFloat, weight: Int = 400) -> CTFont {
        register()
        let key = CodeKey(size: size, weight: weight)
        if let font = codeFonts.withLock({ $0[key]?.font }) {
            return font
        }
        let attributes: [CFString: Any] = [
            kCTFontNameAttribute: "MapleMonoNL-Regular",
            kCTFontVariationAttribute: [0x7767_6874: weight],
            kCTFontFeatureSettingsAttribute: [
                [kCTFontFeatureTypeIdentifierKey: kLigaturesType, kCTFontFeatureSelectorIdentifierKey: kCommonLigaturesOffSelector],
                [kCTFontFeatureTypeIdentifierKey: kContextualAlternatesType, kCTFontFeatureSelectorIdentifierKey: kContextualAlternatesOffSelector],
            ],
        ]
        let made = MadeFont(font: CTFontCreateWithFontDescriptor(CTFontDescriptorCreateWithAttributes(attributes as CFDictionary), size, nil))
        codeFonts.withLock { $0[key] = made }
        return made.font
    }

    private struct CodeKey: Hashable {
        let size: CGFloat
        let weight: Int
    }

    /// A font made once and never changed, shared between threads.
    private struct MadeFont: @unchecked Sendable {
        let font: CTFont
    }

    private static let codeFonts = Mutex<[CodeKey: MadeFont]>([:])
}

extension View {
    /// Maple Mono at `size`, growing with the user's text size.
    public func codeFont(_ size: CGFloat, weight: Int = 400, relativeTo style: Font.TextStyle = .body) -> some View {
        modifier(CodeFont(size: size, weight: weight, style: style))
    }
}

private struct CodeFont: ViewModifier {
    @ScaledMetric private var size: CGFloat
    private let weight: Int

    init(size: CGFloat, weight: Int, style: Font.TextStyle) {
        _size = ScaledMetric(wrappedValue: size, relativeTo: style)
        self.weight = weight
    }

    func body(content: Content) -> some View {
        content.font(Font(PhoneFonts.code(size: size, weight: weight)))
    }
}
