// Ported in part from desktop/app/src/main-process/authenticated-image-filter.ts
//
// Which requests carry the signed-in account's token: the ones GitHub serves
// privately (GitHub Enterprise Server's avatars API and repository assets,
// the images in pull request descriptions). The images in descriptions,
// reviews, and comments load here with that rule (the design system's
// `ImageAuthorization`), and avatars through a `GitHubAvatarLoader` that
// knows the window's accounts, each through the account of the repository
// it belongs to (`ImageTokens`). A token goes only to the origin of the
// account it belongs to, never across a redirect to another origin. An
// image that failed isn't tried again for 5 minutes, or until the network
// comes back.

import CoreGraphics
import EspalierCore
import EspalierSupport
import Foundation
import GitHubKit
import Observation
import Synchronization
import os

nonisolated private let logger = Log.logger(category: "images")

/// Loads images from the web for views that show them (pull request
/// descriptions, reviews, comments). The windows' avatar loader also loads
/// these; under a loader that doesn't (the monogram loader), images show
/// as links.
nonisolated public protocol RemoteImageLoading: Sendable {
    /// The image at `url`, if `account` (the repository's) already loaded
    /// it.
    func cachedImage(at url: URL, account: AccountIdentity?, maximumPixels: Int) -> CGImage?

    /// Loads the image at `url` through `account` (the repository's) where
    /// GitHub serves it privately, downsampled to at most `maximumPixels` on
    /// its longer side, or nil when it can't be loaded.
    func image(at url: URL, account: AccountIdentity?, maximumPixels: Int) async -> CGImage?
}

/// A window's image loader: avatars through its `GitHubAvatarLoader`, and
/// the images in pull request descriptions with the signed-in accounts'
/// tokens where GitHub serves them privately.
nonisolated public final class AuthenticatedImageLoader: AvatarLoading, RemoteImageLoading, @unchecked Sendable {
    /// How long an image that failed isn't tried again.
    static let retryInterval: TimeInterval = 5 * 60

    private let session: URLSession
    private let avatars: GitHubAvatarLoader
    private let now: @Sendable () -> Date
    private let tokens = Mutex(ImageTokens())
    private let images: any ImageCache
    /// When each failed image last failed.
    private let failures = Mutex<[ImageKey: Date]>([:])
    private let inFlight = InFlightLoads<ImageKey, CGImageBox?>()
    private var networkRegistration: NetworkReturnRegistration?

    /// - Parameters:
    ///   - session: Where requests go.
    ///   - avatars: The window's avatars.
    public convenience init(session: URLSession = .shared, avatars: GitHubAvatarLoader) {
        self.init(session: session, avatars: avatars, now: { Date() }, network: .shared)
    }

    /// - Parameter images: Where loaded images are kept.
    init(
        session: URLSession,
        avatars: GitHubAvatarLoader,
        now: @escaping @Sendable () -> Date,
        network: NetworkReturnMonitor?,
        images: any ImageCache = EvictingImageCache(countLimit: 500)
    ) {
        self.session = session
        self.avatars = avatars
        self.now = now
        self.images = images
        networkRegistration = network?.register { [weak self] in
            self?.failures.withLock { $0.removeAll() }
        }
    }

    // MARK: Accounts

    /// Uses the tokens of `accounts` from now on, for images and avatars.
    /// Images loaded with the old tokens are forgotten.
    public func setAccounts(_ accounts: [Account]) {
        let new = ImageTokens(accounts)
        let changed = tokens.withLock { tokens -> Bool in
            defer { tokens = new }
            return tokens != new
        }
        if changed {
            images.removeAllObjects()
            failures.withLock { $0.removeAll() }
        }
        avatars.setAccounts(accounts)
    }

    /// Keeps the loader's tokens those of `accounts`' signed-in accounts.
    @MainActor
    public func follow(_ accounts: AccountsModel) {
        let current = withObservationTracking {
            accounts.accounts
        } onChange: { [weak self, weak accounts] in
            Task { @MainActor in
                guard let self, let accounts else {
                    return
                }
                self.follow(accounts)
            }
        }
        setAccounts(current)
    }

    // MARK: Avatars

    public func cachedImage(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) -> CGImage? {
        avatars.cachedImage(for: identity, pointSize: pointSize, scale: scale)
    }

    public func image(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) async -> CGImage? {
        await avatars.image(for: identity, pointSize: pointSize, scale: scale)
    }

    // MARK: Images

    public func cachedImage(at url: URL, account: AccountIdentity?, maximumPixels: Int) -> CGImage? {
        let credential = tokens.withLock { $0 }.credential(for: url, account: account)
        return images.object(forKey: ImageKey(url: url, account: credential?.account))?.image
    }

    public func image(at url: URL, account: AccountIdentity?, maximumPixels: Int) async -> CGImage? {
        let credential = tokens.withLock { $0 }.credential(for: url, account: account)
        let key = ImageKey(url: url, account: credential?.account)
        if let image = images.object(forKey: key)?.image {
            return image
        }
        let started = now()
        let recentlyFailed = failures.withLock { failures in
            failures[key].map { started.timeIntervalSince($0) < Self.retryInterval } ?? false
        }
        guard !recentlyFailed, let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http" else {
            return nil
        }
        let loaded = await inFlight.load(key) { [session] in
            await Self.fetch(url, token: credential?.token, session: session, maximumPixels: maximumPixels)
        }
        if let image = loaded?.image {
            images.setObject(CGImageBox(image), forKey: key)
            return image
        }
        let failedAt = now()
        failures.withLock { $0[key] = failedAt }
        return nil
    }

    /// Downloads and decodes an image, off the main actor. The token goes
    /// only to the URL's own origin: a redirect elsewhere (GitHub sends
    /// private assets to signed URLs on another host) drops it.
    @concurrent
    private static func fetch(_ url: URL, token: String?, session: URLSession, maximumPixels: Int) async -> CGImageBox? {
        var request = URLRequest(url: url)
        request.httpShouldHandleCookies = false
        if let token {
            request.setValue("token \(token)", forHTTPHeaderField: "Authorization")
        }
        do {
            let (data, response) = try await session.data(for: request, delegate: SameOriginAuthorization())
            guard let status = (response as? HTTPURLResponse)?.statusCode, (200..<300).contains(status) else {
                logger.info("An image didn't load: \((response as? HTTPURLResponse)?.statusCode ?? 0, privacy: .public)")
                return nil
            }
            return CGImageBox(GitHubAvatarLoader.downsample(data, maximumPixels: maximumPixels))
        } catch {
            logger.info("An image didn't load: \(error.localizedDescription, privacy: .public)")
            return nil
        }
    }
}

extension WindowContext {
    /// Makes the window's image loader one that knows the app's accounts
    /// and follows them (GitHub's actions do this for every window), with
    /// its own avatars, looked up through the app's GitHub runtime.
    func useAuthenticatedImageLoader() {
        let loader = AuthenticatedImageLoader(avatars: GitHubAvatarLoader(runtime: app.environment.gitHub))
        loader.follow(app.accounts)
        avatarLoader = loader
    }
}
