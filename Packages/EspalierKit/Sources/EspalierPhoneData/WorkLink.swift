// The link that opens a piece of work in the app: `espalier://work?id=…`,
// from the widgets.

import EspalierLink
import Foundation

public enum WorkLink {
    public static func url(for work: WorkID) -> URL {
        var components = URLComponents()
        components.scheme = "espalier"
        components.host = "work"
        components.queryItems = [URLQueryItem(name: "id", value: work.rawValue)]
        guard let url = components.url else {
            preconditionFailure("A work's link is always a valid URL")
        }
        return url
    }

    /// The work a link names; nil when it's another link.
    public static func work(in url: URL) -> WorkID? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "espalier", components.host?.lowercased() == "work"
        else {
            return nil
        }
        return components.queryItems?.first { $0.name == "id" }?.value.map(WorkID.init(rawValue:))
    }
}
