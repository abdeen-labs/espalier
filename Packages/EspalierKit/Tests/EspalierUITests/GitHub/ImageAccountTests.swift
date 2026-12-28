// Which account's token loads an avatar or a private image, with two
// accounts signed in to each server.

import CoreGraphics
@testable import EspalierUI
import Foundation
import GitHubKit
import ImageIO
import Testing
import TestSupport
import UniformTypeIdentifiers

@Suite("Accounts of avatars and images", .hangGuard(minutes: 5))
struct ImageAccountTests {
    static let ghes = "https://ghe.example.com/api/v3"
    static let gheCom = "https://api.octo.ghe.com"

    let server = MockGitHub()

    private static func account(_ login: String, _ endpoint: String) -> Account {
        Account(
            login: login, endpoint: endpoint, token: "token-\(login)", emails: [], avatarURL: "",
            id: login.count, name: login, plan: "free"
        )
    }

    private static let accounts = [account("home", ghes), account("work", ghes), account("home", gheCom), account("work", gheCom)]

    private static func identity(_ login: String, _ endpoint: String) -> AccountIdentity {
        AccountIdentity(endpoint: endpoint, login: login)
    }

    /// A PNG of one pixel.
    private static func png() throws -> Data {
        let context = try #require(CGContext(
            data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        let data = NSMutableData()
        let destination = try #require(CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(destination, try #require(context.makeImage()), nil)
        #expect(CGImageDestinationFinalize(destination))
        return data as Data
    }

    /// Answers `path` with an image for the account `login`, and 404 for
    /// everyone else, as GitHub does.
    private func serve(_ path: String, to login: String) throws {
        let image = try Self.png()
        server.on("GET", path) { request in
            request.header("Authorization") == "token token-\(login)" ? .http(status: 200, headers: [:], body: image) : .status(404)
        }
    }

    private func makeLoader() -> AuthenticatedImageLoader {
        let avatars = GitHubAvatarLoader(session: server.session, runtime: server.runtime, now: { Date() }, supportsAvatarsAPI: { _ in true }, network: nil)
        let loader = AuthenticatedImageLoader(session: server.session, avatars: avatars, now: { Date() }, network: nil)
        loader.setAccounts(Self.accounts)
        return loader
    }

    @Test("an Enterprise Server avatar loads through the repository's account, and shows only for it")
    func enterpriseAvatar() async throws {
        try serve("/api/v3/enterprise/avatars/u/e", to: "work")
        let loader = makeLoader()
        func user(_ login: String) -> AvatarUser {
            AvatarUser(email: "joe@example.com", avatarURL: nil, name: "Joe", endpoint: Self.ghes, account: Self.identity(login, Self.ghes))
        }

        #expect(await loader.image(for: user("work"), pointSize: 16, scale: 1) != nil)
        #expect(loader.cachedImage(for: user("work"), pointSize: 16, scale: 1) != nil)
        #expect(loader.cachedImage(for: user("home"), pointSize: 16, scale: 1) == nil)
        #expect(await loader.image(for: user("home"), pointSize: 16, scale: 1) == nil)
        #expect(server.requests.map { $0.header("Authorization") } == ["token token-work", "token token-home"])
    }

    @Test("a ghe.com user is looked up through the repository's account")
    func userLookup() async throws {
        let image = try Self.png()
        server.on("GET", "/users/joe") { request in
            guard request.header("Authorization")?.hasSuffix("token-work") == true else {
                return .status(404)
            }
            return .json(["id": 7, "login": "joe", "avatar_url": "https://avatars.example.com/joe", "html_url": "", "type": "User"])
        }
        server.on("GET", "/joe", respond: .http(status: 200, headers: [:], body: image))
        let loader = makeLoader()
        func user(_ login: String) -> AvatarUser {
            AvatarUser(
                email: getStealthEmailForUser(7, "joe", Self.gheCom), avatarURL: nil, name: "Joe",
                endpoint: Self.gheCom, account: Self.identity(login, Self.gheCom)
            )
        }

        #expect(await loader.image(for: user("home"), pointSize: 16, scale: 1) == nil)
        #expect(await loader.image(for: user("work"), pointSize: 16, scale: 1) != nil)
        #expect(loader.cachedImage(for: user("home"), pointSize: 16, scale: 1) == nil)
    }

    @Test("a private image loads through the repository's account, and shows only for it")
    func privateImage() async throws {
        let url = try #require(URL(string: "https://ghe.example.com/user-attachments/assets/1234"))
        try serve(url.path, to: "work")
        let loader = makeLoader()
        let (home, work) = (Self.identity("home", Self.ghes), Self.identity("work", Self.ghes))

        #expect(await loader.image(at: url, account: home, maximumPixels: 100) == nil)
        #expect(await loader.image(at: url, account: work, maximumPixels: 100) != nil)
        #expect(loader.cachedImage(at: url, account: home, maximumPixels: 100) == nil)
        #expect(loader.cachedImage(at: url, account: work, maximumPixels: 100) != nil)
    }

    typealias CredentialCase = (url: String, login: String?, endpoint: String, token: String?)

    static let credentialCases: [NamedCase<CredentialCase>] = [
        NamedCase("the account asked for", ("https://ghe.example.com/o/r/assets/1/2", "work", ghes, "token-work")),
        NamedCase("no account asked for", ("https://ghe.example.com/o/r/assets/1/2", nil, ghes, "token-home")),
        NamedCase("an account that isn't signed in", ("https://ghe.example.com/o/r/assets/1/2", "gone", ghes, nil)),
        NamedCase("another server than the account's", ("https://ghe.example.com/o/r/assets/1/2", "work", gheCom, "token-home")),
        NamedCase("a server without an account", ("https://evil.example.com/o/r/assets/1/2", "work", ghes, nil)),
        NamedCase("a public path", ("https://ghe.example.com/logo.png", "work", ghes, nil)),
    ]

    @Test("a request's token is the account's asked for, on its own server only", arguments: credentialCases)
    func credentials(_ testCase: NamedCase<CredentialCase>) throws {
        let (url, login, endpoint, token) = testCase.value
        let credential = ImageTokens(Self.accounts).credential(
            for: try #require(URL(string: url)),
            account: login.map { Self.identity($0, endpoint) }
        )
        #expect(credential?.token == token)
    }

    @Test("GitHub.com's token goes to github.com's private images")
    func dotCom() throws {
        let endpoint = getDotComAPIEndpoint()
        let tokens = ImageTokens([Self.account("home", endpoint), Self.account("work", endpoint)])
        let url = try #require(URL(string: "https://github.com/user-attachments/assets/1234"))
        #expect(tokens.credential(for: url, account: Self.identity("work", endpoint))?.token == "token-work")
    }
}
