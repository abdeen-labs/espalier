// Whether "Open with Default App" opens a file or reveals it in the Finder.
// desktop reveals Terminal profiles instead of opening them
// (desktop/app/src/ui/lib/default-file-action.ts); Espalier reveals
// anything that opening would run, as a file in a repository can be anything.

import EspalierSupport
import Foundation
import UniformTypeIdentifiers

/// What "Open with Default App" does with a file.
enum DefaultFileAction: Sendable, Equatable {
    /// Opens it in its default app.
    case open
    /// Shows it in the Finder, selected, because opening it would run
    /// something.
    case reveal
}

/// What "Open with Default App" does with the file at `path`. It reveals
/// the file when opening it would run something:
/// - because of what it is (`OpenedFileKind.runsWhenOpened`);
/// - because the app macOS would open it with runs it
///   (`OpenedFileKind.runs(in:)`);
/// - or because it's a script or an executable (`OpenedFileKind.isScript`)
///   and that app isn't known to edit it (`OpenedFileKind.isEdited(in:)`):
///   an app can run a script it claims as a viewer, or claim nothing for a
///   file it was set to open with Open With ▸ Always.
///
/// It opens anything else.
///
/// - Returns: Nil when the file can't be read, as when it no longer exists.
@MainActor
func defaultFileAction(for path: String, workspace: any WorkspaceService) async -> DefaultFileAction? {
    guard let kind = await OpenedFileKind.read(path) else {
        return nil
    }
    if kind.runsWhenOpened {
        return .reveal
    }
    let documentTypes = workspace.defaultApplication(toOpen: URL(exactFilePath: path))
        .map { workspace.documentTypes(ofApplicationAt: $0) }
    if let documentTypes, kind.runs(in: documentTypes) {
        return .reveal
    }
    if kind.isScript, !kind.isEdited(in: documentTypes ?? []) {
        return .reveal
    }
    return .open
}

/// A file as Launch Services sees it when opening it: what decides whether
/// opening it runs something.
struct OpenedFileKind: Sendable, Equatable {
    /// The file's content type identifier and those of every type it
    /// conforms to, lowercased.
    var contentTypes: [String]
    /// Whether it's a package: a directory the Finder shows as one file, such
    /// as an app.
    var isPackage: Bool
    /// Its filename extension, lowercased, without the dot; empty without one.
    var filenameExtension: String

    /// The kind of the file at `path`, read from the file system (the
    /// content type, so an executable with no extension is
    /// `public.unix-executable`) after following symbolic links, as opening
    /// it would.
    ///
    /// - Returns: Nil when it can't be read: the file, or a link's target,
    ///   doesn't exist.
    @concurrent
    static func read(_ path: String) async -> OpenedFileKind? {
        guard let resolved = Darwin.realpath(path, nil) else {
            return nil
        }
        let target = String(cString: resolved)
        free(resolved)
        let values = try? URL(exactFilePath: target).resourceValues(forKeys: [.contentTypeKey, .isPackageKey])
        guard let contentType = values?.contentType else {
            return nil
        }
        return OpenedFileKind(
            contentTypes: ([contentType] + contentType.supertypes).map { $0.identifier.lowercased() },
            isPackage: values?.isPackage ?? false,
            filenameExtension: String(POSIXPath.extname(target).dropFirst()).lowercased()
        )
    }

    /// Content types that run something when opened, whichever app opens
    /// them.
    private static let runningContentTypes: Set<String> = [
        // A program, or a script with the executable bit and no extension.
        "public.unix-executable",
        // An app, also as a file.
        "com.apple.application",
        // Packages: apps, Automator workflows, preference panes, plug-ins.
        "com.apple.package",
        "com.apple.bundle",
        // `.command` and `.tool`, which Terminal runs.
        "com.apple.terminal.shell-script",
        // `.terminal`: a Terminal profile, which runs its command when
        // opened.
        "com.apple.terminal.settings",
        // `.jar`, which Jar Launcher runs.
        "com.sun.java-archive",
        // Location files (`.fileloc`, `.webloc`, `.inetloc`, `.url`), which
        // open the location in them: an app, or a script, as well as a web
        // page.
        "public.stored-url",
        // A Finder alias, which opens what it points to.
        "com.apple.resolvable",
    ]

    /// Whether opening it runs something whichever app opens it: it's a
    /// package, or its content type is one of `runningContentTypes`.
    var runsWhenOpened: Bool {
        isPackage || contentTypes.contains(where: Self.runningContentTypes.contains)
    }

    /// Whether it's a script or an executable (`public.script` or
    /// `public.executable`): shell, Python, Ruby, Perl, AppleScript, and
    /// JavaScript files, and Windows programs, which an app such as
    /// CrossOver runs. One opens only in an app that edits it
    /// (`isEdited(in:)`).
    var isScript: Bool {
        contentTypes.contains("public.script") || contentTypes.contains("public.executable")
    }

    /// Whether an app that declares `documentTypes` runs this file when it
    /// opens it: it claims, with the role `Shell`, executables (as Terminal,
    /// iTerm, and Ghostty do), Terminal's scripts, or this file. Then it runs
    /// whatever it's set to open, such as `.sh` files, even those it claims
    /// as `Editor` too, as Ghostty does.
    func runs(in documentTypes: [ApplicationDocumentType]) -> Bool {
        documentTypes.contains { documentType in
            guard documentType.hasRole("Shell") else {
                return false
            }
            let claimsExecutables = documentType.contentTypes.contains { claimed in
                let claimed = claimed.lowercased()
                return claimed == "public.unix-executable" || claimed == "com.apple.terminal.shell-script"
            }
            return claimsExecutables || claims(documentType)
        }
    }

    /// Whether an app that declares `documentTypes` edits this file: it
    /// claims it with the role `Editor`, as Xcode claims `public.script` and
    /// TextEdit `public.plain-text`.
    func isEdited(in documentTypes: [ApplicationDocumentType]) -> Bool {
        documentTypes.contains { $0.hasRole("Editor") && claims($0) }
    }

    /// Whether `documentType` covers this file: it names the file's type or
    /// a type it conforms to, or its extension, or any extension (`*`).
    private func claims(_ documentType: ApplicationDocumentType) -> Bool {
        documentType.contentTypes.contains { contentTypes.contains($0.lowercased()) }
            || documentType.filenameExtensions.contains { claimed in
                claimed == "*" || (!filenameExtension.isEmpty && claimed.lowercased() == filenameExtension)
            }
    }
}

private extension ApplicationDocumentType {
    /// Whether its `CFBundleTypeRole` is `role`, in any case.
    func hasRole(_ role: String) -> Bool {
        self.role?.caseInsensitiveCompare(role) == .orderedSame
    }
}
