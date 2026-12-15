import EspalierCore
import Foundation

/// Records the URLs opened and the paths revealed, opening nothing.
@MainActor
public final class RecordingWorkspace: WorkspaceService {
    public private(set) var openedURLs: [URL] = []
    public private(set) var revealedPaths: [String] = []
    /// What `open` returns.
    public var opens = true
    /// The default app of each file, by path; a file not in it has none.
    public var defaultApplications: [String: URL] = [:]
    /// The document types each app declares; an app not in it declares
    /// none.
    public var applicationDocumentTypes: [URL: [ApplicationDocumentType]] = [:]

    public init() {}

    public func open(_ url: URL) -> Bool {
        openedURLs.append(url)
        return opens
    }

    public func revealInFinder(_ path: String) {
        revealedPaths.append(path)
    }

    public func defaultApplication(toOpen url: URL) -> URL? {
        defaultApplications[url.path(percentEncoded: false)]
    }

    public func documentTypes(ofApplicationAt url: URL) -> [ApplicationDocumentType] {
        applicationDocumentTypes[url] ?? []
    }
}
