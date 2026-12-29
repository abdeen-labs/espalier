// The font files Espalier bundles, for the Mac and iPhone apps: Allo for text
// and Maple Mono for code (Resources/Fonts, each family with its license).

import CoreText
import Foundation

/// The bundled font files, registered for this process.
public enum BundledFonts {
    /// The bundled fonts' folder, with each family's license.
    public static var directory: URL? {
        Bundle.module.url(forResource: "Fonts", withExtension: nil)
    }

    /// Registers every bundled font for the process, once.
    ///
    /// - Returns: What went wrong, for the caller to log; the same on every
    ///   call.
    @discardableResult
    public static func register() -> [String] {
        failures
    }

    private static let failures: [String] = {
        guard let directory else {
            return ["The bundled fonts are missing"]
        }
        let files = (FileManager.default.enumerator(at: directory, includingPropertiesForKeys: nil)?.allObjects as? [URL] ?? [])
            .filter { $0.pathExtension == "ttf" }
        return files.compactMap { file in
            var error: Unmanaged<CFError>?
            guard !CTFontManagerRegisterFontsForURL(file as CFURL, .process, &error) else { return nil }
            let failure = error?.takeRetainedValue()
            // Registered already (by another copy of the bundle) is fine.
            if let failure, CFErrorGetCode(failure) == CTFontManagerError.alreadyRegistered.rawValue {
                return nil
            }
            return "Couldn't register \(file.lastPathComponent): \(failure.map { String(describing: $0) } ?? "unknown error")"
        }
    }()
}
