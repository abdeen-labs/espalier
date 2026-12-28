// Ported in part from desktop/app/src/ui/lib/avatar.tsx
//
// Who an avatar shows is GitHubKit's `AvatarUser`. An avatar tries each
// source that can supply one, in order, and is a monogram only when none
// can.
// - The API's avatar URL when it's known (accounts, reviewers, pull request
//   authors, bots resolved below), with `s` set; not on an Enterprise
//   Server, where it sits behind private mode.
// - Bots: GitHub.com's known bots by their apps' avatars, matched by their
//   noreply addresses; any other `[bot]` noreply login through the API's
//   user lookup, with the repository's account, kept per account, endpoint,
//   and email (ghe.com's for 50 minutes). On ghe.com every
//   noreply login resolves this way: its email form needs an avatar token
//   Espalier can't get.
// - By email: GitHub.com's (a noreply address with a user ID by that ID),
//   also for repositories with no GitHub host (`endpoint ??
//   getDotComAPIEndpoint()`), so GitHub sees the emails of the authors whose
//   commits are browsed; an Enterprise Server 3.0 or later through its
//   avatars API, with the token of the repository's account, or without one (servers outside private mode answer). Older servers have no
//   such API.
// GitHub's stand-in for an email it doesn't know (one generated image, the
// same for everyone) isn't an avatar: the monogram shows, and the answer is
// kept like a loaded image. A failure isn't tried again for 5 minutes, or
// until the network comes back. A token goes only to its own origin, never
// across a redirect to another.

import CryptoKit
import EspalierSupport
import Foundation
import GitHubKit
import ImageIO
import Network
import SwiftUI
import Synchronization
import os

nonisolated private let logger = Log.logger(category: "avatars")

/// Loads avatars. Views get the loader from the environment, so each window
/// can have a loader that knows its accounts.
nonisolated public protocol AvatarLoading: Sendable {
    /// The image, if it's already loaded (for table cells, without waiting).
    func cachedImage(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) -> CGImage?

    /// Loads the image, or returns nil when the avatar is a monogram.
    func image(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) async -> CGImage?
}

/// Never loads anything: every avatar is a monogram. The environment's
/// loader outside a window.
nonisolated public struct MonogramAvatarLoader: AvatarLoading {
    public init() {}

    public func cachedImage(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) -> CGImage? {
        nil
    }

    public func image(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) async -> CGImage? {
        nil
    }
}

// MARK: Where an avatar comes from

/// The URLs to try for `user`'s avatar at `size` pixels, in order: the
/// API's avatar URL when it's known and not an Enterprise Server's, then the
/// email form of the user's server, or GitHub.com's when the repository has
/// no GitHub host. Empty for an Enterprise Server without the avatars API.
///
/// A GitHub.com noreply address with a user ID loads by that ID, and ghe.com
/// has no email form (it needs an avatar token), so its API avatar URL is
/// tried on its own.
nonisolated public func avatarURLCandidates(for user: AvatarUser, size: Int, supportsAvatarsAPI: Bool) -> [URL] {
    let endpoint = user.endpoint ?? getDotComAPIEndpoint()
    var candidates: [URL] = []
    // The API's URLs are on load-balanced avatar hosts; an Enterprise
    // Server's are behind private mode.
    if !isGHES(endpoint), let avatarURL = user.avatarURL, let url = sizedAvatarURL(avatarURL, size: size) {
        candidates.append(url)
    }
    if isGHES(endpoint), !supportsAvatarsAPI {
        // An old Enterprise Server: nothing gets past private mode.
        return []
    }
    if !isGHE(endpoint), !user.email.isEmpty, let url = emailAvatarURL(email: user.email, endpoint: endpoint, size: size) {
        candidates.append(url)
    }
    return candidates
}

/// `string` with its `s` query parameter set to `size`, the API's avatar
/// URLs being sized for GitHub's pages.
nonisolated func sizedAvatarURL(_ string: String, size: Int) -> URL? {
    guard var components = URLComponents(string: string), components.scheme != nil else {
        return nil
    }
    var items = (components.percentEncodedQueryItems ?? []).filter { $0.name != "s" }
    items.append(URLQueryItem(name: "s", value: String(size)))
    components.percentEncodedQueryItems = items
    return components.url
}

/// The avatar of an email on `endpoint`'s server: an Enterprise Server's
/// avatars API, or GitHub.com's (by user ID for a noreply address that has
/// one).
nonisolated func emailAvatarURL(email: String, endpoint: String, size: Int) -> URL? {
    let base: String
    if isGHES(endpoint) {
        // Enterprise endpoints have no trailing slash
        // (https://github.example.com/api/v3).
        base = (endpoint.hasSuffix("/") ? endpoint : "\(endpoint)/") + "enterprise/avatars/u/e"
    } else if let id = parseStealthEmail(email, endpoint)?.id {
        return URL(string: "https://avatars.githubusercontent.com/u/\(id)?s=\(size)")
    } else {
        base = "https://avatars.githubusercontent.com/u/e"
    }
    guard var components = URLComponents(string: base) else {
        return nil
    }
    components.percentEncodedQuery = "email=\(formURLEncoded(email))&s=\(size)"
    return components.url
}

/// `string` as `URLSearchParams` writes a value: letters, digits, and `*-._`
/// as they are, a space as `+`, everything else percent-encoded, so a `+` in
/// an address isn't read as a space.
nonisolated func formURLEncoded(_ string: String) -> String {
    let hex = Array("0123456789ABCDEF".utf8)
    var bytes: [UInt8] = []
    bytes.reserveCapacity(string.utf8.count)
    for byte in string.utf8 {
        switch byte {
        case UInt8(ascii: "a")...UInt8(ascii: "z"), UInt8(ascii: "A")...UInt8(ascii: "Z"), UInt8(ascii: "0")...UInt8(ascii: "9"),
             UInt8(ascii: "*"), UInt8(ascii: "-"), UInt8(ascii: "."), UInt8(ascii: "_"):
            bytes.append(byte)
        case UInt8(ascii: " "):
            bytes.append(UInt8(ascii: "+"))
        default:
            bytes += [UInt8(ascii: "%"), hex[Int(byte >> 4)], hex[Int(byte & 0x0F)]]
        }
    }
    return String(decoding: bytes, as: UTF8.self)
}

/// The bot cache's key: "<endpoint>:<email>", GitHub.com's endpoint when
/// the repository has no GitHub host.
nonisolated func avatarLookupKey(_ user: AvatarUser) -> String {
    "\(user.endpoint ?? getDotComAPIEndpoint()):\(user.email)"
}

/// GitHub.com's known bots under both forms of their noreply addresses, by
/// lookup key.
nonisolated let knownBotAvatarURLs: [String: String] = {
    var urls: [String: String] = [:]
    for bot in knownDotComBots {
        for email in [getStealthEmailForUser(bot.userId, bot.login, bot.endpoint), getLegacyStealthEmailForUser(bot.login, bot.endpoint)] {
            urls["\(bot.endpoint):\(email)"] = bot.avatarURL
        }
    }
    return urls
}()

/// The login whose avatar URL the API's user lookup gives: a bot's noreply
/// login, or on ghe.com any noreply login.
/// Nil when the avatar URL is known or the repository has no GitHub host.
nonisolated func avatarLookupLogin(for user: AvatarUser) -> String? {
    guard user.avatarURL == nil, let endpoint = user.endpoint, let login = parseStealthEmail(user.email, endpoint)?.login else {
        return nil
    }
    return login.hasSuffix("[bot]") || isGHE(endpoint) ? login : nil
}

/// GitHub's stand-in for an email it doesn't know: one generated image for
/// everyone, a 420-pixel PNG whatever size is asked, whose ETag is the
/// SHA-256 of its bytes.
nonisolated enum GitHubAvatarStandIn {
    static let digest = "1506265dd79492985d428bf3ac115e873c30eedde97749ace57dff5a0020a0a2"

    /// Whether a response is the stand-in: by its ETag, or by its body's
    /// SHA-256 when it has none.
    static func matches(etag: String?, body: Data, digest: String = digest) -> Bool {
        if let etag, !etag.isEmpty {
            var tag = Substring(etag.trimmingCharacters(in: .whitespaces))
            if tag.hasPrefix("W/") {
                tag = tag.dropFirst(2)
            }
            return tag.trimmingCharacters(in: CharacterSet(charactersIn: "\"")).lowercased() == digest
        }
        return SHA256.hash(data: body).map { String(format: "%02x", $0) }.joined() == digest
    }
}

// MARK: Tokens

/// The signed-in accounts' tokens, for image requests. A request goes
/// through one account: the one asked for (the repository's), or without
/// one, the first signed in to the server. An account asked for that isn't
/// signed in to that server gives no token, never another account's.
nonisolated struct ImageTokens: Sendable, Equatable {
    /// An account and its token.
    struct Credential: Sendable, Equatable {
        var account: AccountIdentity
        var token: String
    }

    private struct Entry: Sendable, Equatable {
        var credential: Credential
        /// Where its token may go.
        var origins: [String]
    }

    private let entries: [Entry]

    init(_ accounts: [Account] = []) {
        entries = accounts.filter { !$0.token.isEmpty }.map {
            Entry(credential: Credential(account: $0.identity, token: $0.token), origins: Self.origins(ofEndpoint: $0.endpoint))
        }
    }

    /// The account, and its token, for a request to `url`; nil when the
    /// request carries no token.
    func credential(for url: URL, account: AccountIdentity?) -> Credential? {
        guard !entries.isEmpty, ImageAuthorization.isPrivatePath(url.path(percentEncoded: true)),
              let origin = ImageAuthorization.origin(of: url.absoluteString)
        else {
            return nil
        }
        return credential(origin: origin, account: account)
    }

    /// The account, and its token, for the API at `endpoint`.
    func credential(endpoint: String, account: AccountIdentity?) -> Credential? {
        guard !entries.isEmpty, let origin = ImageAuthorization.origin(of: endpoint) else {
            return nil
        }
        return credential(origin: origin, account: account)
    }

    private func credential(origin: String, account: AccountIdentity?) -> Credential? {
        // An image on another server than the account's (one linked in a
        // description) goes through an account of that server.
        if let account, Self.origins(ofEndpoint: account.endpoint).contains(origin) {
            return entries.first { $0.credential.account == account }?.credential
        }
        return entries.first { $0.origins.contains(origin) }?.credential
    }

    /// The origins a token for `endpoint` may go to: its own, and for
    /// GitHub.com's API github.com too, where private images live.
    private static func origins(ofEndpoint endpoint: String) -> [String] {
        guard let origin = ImageAuthorization.origin(of: endpoint) else {
            return []
        }
        guard isDotCom(endpoint), let htmlOrigin = ImageAuthorization.origin(of: getHTMLURL(endpoint)) else {
            return [origin]
        }
        return [origin, htmlOrigin]
    }
}

/// An image as the loaders keep it: its URL, and the account whose token
/// loaded it, so what one account may see never shows for another.
nonisolated struct ImageKey: Hashable, Sendable {
    var url: URL
    var account: AccountIdentity?
}

/// Which image requests carry a token: GitHub Enterprise's avatars API and
/// repository assets.
nonisolated enum ImageAuthorization {
    static func isPrivatePath(_ path: String) -> Bool {
        isEnterpriseAvatarPath(path) || (path.contains("/assets/") && isGitHubRepoAssetPath(path))
    }

    static func isEnterpriseAvatarPath(_ pathname: String) -> Bool {
        pathname.hasPrefix("/api/v3/enterprise/avatars/")
    }

    /// Matches paths like `/<owner>/<repo>/assets/<userID>/<guid>`, or
    /// `/user-attachments/assets/<guid>`.
    static func isGitHubRepoAssetPath(_ pathname: String) -> Bool {
        pathname.wholeMatch(of: /\/[^\/]+\/[^\/]+\/assets\/[^\/]+\/[^\/]+\/?/) != nil
            || pathname.wholeMatch(of: /\/user-attachments\/assets\/[^\/]+\/?/) != nil
    }

    /// `new URL(string).origin`, or nil when it isn't an http(s) URL.
    static func origin(of string: String) -> String? {
        guard let url = try? JSURL(string), url.protocol == "https:" || url.protocol == "http:" else {
            return nil
        }
        return url.origin
    }
}

/// Drops the `Authorization` header from a redirect to another origin
/// (GitHub sends private assets to signed URLs on other hosts).
nonisolated final class SameOriginAuthorization: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        completionHandler(Self.redirect(request, from: task.originalRequest))
    }

    /// The redirected request, without the token when it goes to another
    /// origin.
    static func redirect(_ request: URLRequest, from original: URLRequest?) -> URLRequest {
        var redirected = request
        let from = original?.url.flatMap { ImageAuthorization.origin(of: $0.absoluteString) }
        let to = request.url.flatMap { ImageAuthorization.origin(of: $0.absoluteString) }
        if from == nil || from != to {
            redirected.setValue(nil, forHTTPHeaderField: "Authorization")
        }
        return redirected
    }
}

// MARK: The network coming back

/// Tells the loaders when the network comes back, so failures are tried
/// again at once, then posts `GitHubAvatarLoader.networkDidReturn` on the
/// main thread for the views. One watches the system's network path for the
/// process; tests drive their own.
nonisolated final class NetworkReturnMonitor: Sendable {
    /// The process's monitor, watching the network path from its first
    /// registration on.
    static let shared = NetworkReturnMonitor(watchesPath: true)

    private struct State {
        var lastSatisfied: Bool?
        var nextID: UInt64 = 0
        var callbacks: [UInt64: @Sendable () -> Void] = [:]
        var monitor: NWPathMonitor?
    }

    private let watchesPath: Bool
    private let state = Mutex(State())

    init(watchesPath: Bool) {
        self.watchesPath = watchesPath
    }

    deinit {
        state.withLock { $0.monitor?.cancel() }
    }

    /// Calls `callback` whenever the network comes back, until the
    /// registration goes.
    func register(_ callback: @escaping @Sendable () -> Void) -> NetworkReturnRegistration {
        let (id, startsMonitor) = state.withLock { state -> (UInt64, Bool) in
            state.nextID &+= 1
            state.callbacks[state.nextID] = callback
            return (state.nextID, watchesPath && state.monitor == nil)
        }
        if startsMonitor {
            startMonitor()
        }
        return NetworkReturnRegistration { [weak self] in
            self?.state.withLock { _ = $0.callbacks.removeValue(forKey: id) }
        }
    }

    private func startMonitor() {
        let monitor = NWPathMonitor()
        let started = state.withLock { state -> Bool in
            guard state.monitor == nil else {
                return false
            }
            state.monitor = monitor
            return true
        }
        guard started else {
            return
        }
        monitor.pathUpdateHandler = { [weak self] path in
            self?.pathChanged(satisfied: path.status == .satisfied)
        }
        monitor.start(queue: DispatchQueue(label: "com.espalier.avatars.network"))
    }

    /// A new network path: satisfied after one that wasn't means the
    /// network came back.
    func pathChanged(satisfied: Bool) {
        let (returned, callbacks) = state.withLock { state -> (Bool, [@Sendable () -> Void]) in
            defer { state.lastSatisfied = satisfied }
            guard satisfied, state.lastSatisfied == false else {
                return (false, [])
            }
            return (true, Array(state.callbacks.values))
        }
        guard returned else {
            return
        }
        logger.info("The network came back; avatars that failed try again")
        for callback in callbacks {
            callback()
        }
        if Thread.isMainThread {
            NotificationCenter.default.post(name: GitHubAvatarLoader.networkDidReturn, object: self)
        } else {
            DispatchQueue.main.async {
                NotificationCenter.default.post(name: GitHubAvatarLoader.networkDidReturn, object: self)
            }
        }
    }
}

/// Ends a `NetworkReturnMonitor` registration when it goes.
nonisolated final class NetworkReturnRegistration: Sendable {
    private let cancel: @Sendable () -> Void

    init(cancel: @escaping @Sendable () -> Void) {
        self.cancel = cancel
    }

    deinit {
        cancel()
    }
}

// MARK: Loading

/// Loads avatars by the rule above, downsampled and cached (an `NSCache`
/// of decoded images), off the main thread. Without accounts it loads what
/// needs none; `setAccounts(_:)` adds Enterprise Server tokens and the
/// API's user lookup.
nonisolated public final class GitHubAvatarLoader: AvatarLoading, @unchecked Sendable {
    /// A loader for windows that don't set their own (the windows' own
    /// loaders know their accounts).
    public static let shared = GitHubAvatarLoader()

    /// Posted on the main thread when the network comes back, after the
    /// loaders forgot their failures: avatars showing monograms try again.
    /// The object is the monitor that saw it.
    public static let networkDidReturn = Notification.Name("EspalierAvatarNetworkDidReturn")

    /// How long an avatar that failed isn't tried again; failed lookups
    /// too.
    static let retryInterval: TimeInterval = 5 * 60
    /// How long a ghe.com user lookup is kept.
    static let gheLookupLifetime: TimeInterval = 50 * 60

    /// A user lookup: `avatarLookupKey`, and the account that asked.
    private struct LookupKey: Hashable, Sendable {
        var user: String
        var account: AccountIdentity
    }

    private struct Lookup {
        var avatarURL: String
        /// When it's looked up again (ghe.com's); nil: never.
        var expires: Date?
    }

    private struct State {
        /// The accounts' tokens, for the Enterprise avatars API and the
        /// API's user lookup.
        var tokens = ImageTokens()
        /// When each avatar last failed.
        var failures: [ImageKey: Date] = [:]
        /// Avatar URLs the user lookup gave.
        var lookups: [LookupKey: Lookup] = [:]
        /// When each lookup last failed.
        var failedLookups: [LookupKey: Date] = [:]
    }

    private let session: URLSession
    private let runtime: GitHubRuntime?
    private let now: @Sendable () -> Date
    private let supportsAvatarsAPI: @Sendable (String) -> Bool
    /// Loaded images; an empty box is GitHub's stand-in.
    private let images: any ImageCache
    private let state = Mutex(State())
    private let fetches = InFlightLoads<ImageKey, AvatarFetch>()
    private let userLookups = InFlightLoads<LookupKey, String?>()
    private var networkRegistration: NetworkReturnRegistration?

    /// - Parameters:
    ///   - session: Where images are requested.
    ///   - runtime: The GitHub runtime for user lookups (nil: the current
    ///     one).
    ///   - now: The clock.
    ///   - supportsAvatarsAPI: Whether an Enterprise Server has the avatars
    ///     API (3.0 or later).
    ///   - network: Tells the loader when the network comes back.
    ///   - images: Where loaded images are kept.
    public convenience init(session: URLSession = .shared, runtime: GitHubRuntime? = nil) {
        self.init(session: session, runtime: runtime, now: { Date() }, supportsAvatarsAPI: nil, network: .shared)
    }

    init(
        session: URLSession,
        runtime: GitHubRuntime?,
        now: @escaping @Sendable () -> Date,
        supportsAvatarsAPI: (@Sendable (String) -> Bool)?,
        network: NetworkReturnMonitor?,
        images: any ImageCache = EvictingImageCache(countLimit: 2_000)
    ) {
        self.session = session
        self.runtime = runtime
        self.now = now
        self.supportsAvatarsAPI = supportsAvatarsAPI ?? { GitHubKit.supportsAvatarsAPI($0, runtime: runtime ?? .current) }
        self.images = images
        networkRegistration = network?.register { [weak self] in
            self?.forgetFailures()
        }
    }

    // MARK: Accounts

    /// Uses `accounts`' tokens from now on, each for its own server's
    /// Enterprise avatars and user lookup. Images loaded with the old
    /// tokens, lookups, and failures are forgotten.
    public func setAccounts(_ accounts: [Account]) {
        let tokens = ImageTokens(accounts)
        let changed = state.withLock { state -> Bool in
            guard state.tokens != tokens else {
                return false
            }
            state.tokens = tokens
            state.lookups.removeAll()
            state.failures.removeAll()
            state.failedLookups.removeAll()
            return true
        }
        if changed {
            images.removeAllObjects()
        }
    }

    /// Forgets failed avatars and lookups, so they're tried again at once
    /// (the network came back).
    func forgetFailures() {
        state.withLock { state in
            state.failures.removeAll()
            state.failedLookups.removeAll()
        }
    }

    // MARK: Avatars

    public func cachedImage(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) -> CGImage? {
        let size = Self.pixels(pointSize, scale)
        let user = knownUser(identity, includingExpired: true)
        let now = now()
        for url in candidates(for: user, size: size) {
            let key = ImageKey(url: url, account: credential(for: url, identity)?.account)
            if let box = images.object(forKey: key) {
                if let image = box.image {
                    return image
                }
                // GitHub's stand-in: no avatar here.
                continue
            }
            if hasFailedRecently(key, at: now) {
                continue
            }
            // Not loaded yet.
            return nil
        }
        return nil
    }

    public func image(for identity: AvatarUser, pointSize: CGFloat, scale: CGFloat) async -> CGImage? {
        let size = Self.pixels(pointSize, scale)
        let user = await resolvedUser(identity)
        for url in candidates(for: user, size: size) {
            let credential = credential(for: url, identity)
            let key = ImageKey(url: url, account: credential?.account)
            if let box = images.object(forKey: key) {
                if let image = box.image {
                    return image
                }
                continue
            }
            if hasFailedRecently(key, at: now()) {
                continue
            }
            let fetched = await fetches.load(key) { [session] in
                await Self.fetch(url, token: credential?.token, session: session, maximumPixels: size)
            }
            switch fetched {
            case .image(let box):
                images.setObject(box, forKey: key)
                return box.image
            case .standIn:
                images.setObject(CGImageBox(nil), forKey: key)
            case .failure:
                let failedAt = now()
                state.withLock { $0.failures[key] = failedAt }
            }
        }
        return nil
    }

    /// The avatar's pixel size.
    private static func pixels(_ pointSize: CGFloat, _ scale: CGFloat) -> Int {
        Int((pointSize * scale).rounded(.up))
    }

    private func candidates(for user: AvatarUser, size: Int) -> [URL] {
        avatarURLCandidates(for: user, size: size, supportsAvatarsAPI: supportsAvatarsAPI(user.endpoint ?? getDotComAPIEndpoint()))
    }

    /// The account and token a request for `url`, one of `user`'s avatars,
    /// carries.
    private func credential(for url: URL, _ user: AvatarUser) -> ImageTokens.Credential? {
        state.withLock { $0.tokens }.credential(for: url, account: user.account)
    }

    /// Whether the image failed less than `retryInterval` ago; older failures
    /// are pruned.
    private func hasFailedRecently(_ key: ImageKey, at now: Date) -> Bool {
        state.withLock { state in
            guard let failed = state.failures[key] else {
                return false
            }
            if now.timeIntervalSince(failed) < Self.retryInterval {
                return true
            }
            state.failures[key] = nil
            return false
        }
    }

    // MARK: Users

    /// `identity` with the avatar URL known without asking GitHub: a known
    /// bot's, or one the user lookup gave (an expired ghe.com lookup still
    /// finds an image already loaded).
    private func knownUser(_ identity: AvatarUser, includingExpired: Bool) -> AvatarUser {
        guard identity.avatarURL == nil else {
            return identity
        }
        let key = avatarLookupKey(identity)
        if let avatarURL = knownBotAvatarURLs[key] {
            return Self.user(identity, avatarURL: avatarURL)
        }
        guard let endpoint = identity.endpoint, avatarLookupLogin(for: identity) != nil else {
            return identity
        }
        let now = now()
        let found = state.withLock { state in
            state.tokens.credential(endpoint: endpoint, account: identity.account).flatMap {
                state.lookups[LookupKey(user: key, account: $0.account)]
            }
        }
        guard let lookup = found,
              includingExpired || lookup.expires.map({ now < $0 }) ?? true
        else {
            return identity
        }
        return Self.user(identity, avatarURL: lookup.avatarURL)
    }

    /// `identity` with its avatar URL, asking GitHub's user lookup for a
    /// bot's (or a ghe.com user's) through the account it loads with.
    private func resolvedUser(_ identity: AvatarUser) async -> AvatarUser {
        let known = knownUser(identity, includingExpired: false)
        guard known.avatarURL == nil, let endpoint = identity.endpoint, let login = avatarLookupLogin(for: identity) else {
            return known
        }
        guard let credential = state.withLock({ $0.tokens }).credential(endpoint: endpoint, account: identity.account) else {
            return known
        }
        let key = LookupKey(user: avatarLookupKey(identity), account: credential.account)
        let token = credential.token
        let started = now()
        let recentlyFailed = state.withLock { state in
            state.failedLookups[key].map { started.timeIntervalSince($0) < Self.retryInterval } ?? false
        }
        guard !recentlyFailed else {
            return known
        }
        let runtime = runtime ?? .current
        let avatarURL = await userLookups.load(key) {
            await Self.lookUpAvatarURL(login: login, endpoint: endpoint, token: token, runtime: runtime)
        }
        let finished = now()
        state.withLock { state in
            if let avatarURL {
                state.lookups[key] = Lookup(avatarURL: avatarURL, expires: isGHE(endpoint) ? finished.addingTimeInterval(Self.gheLookupLifetime) : nil)
                state.failedLookups[key] = nil
            } else {
                state.failedLookups[key] = finished
            }
        }
        return avatarURL.map { Self.user(identity, avatarURL: $0) } ?? known
    }

    private static func user(_ identity: AvatarUser, avatarURL: String) -> AvatarUser {
        var user = identity
        user.avatarURL = avatarURL
        return user
    }

    /// The user's avatar URL from the API, or nil when there's no such user
    /// or the request failed.
    @concurrent
    private static func lookUpAvatarURL(login: String, endpoint: String, token: String, runtime: GitHubRuntime) async -> String? {
        do {
            let user = try await API(endpoint: endpoint, token: token, runtime: runtime).fetchUser(login: login)
            guard let avatarURL = user?.avatarURL, !avatarURL.isEmpty else {
                return nil
            }
            return avatarURL
        } catch {
            return nil
        }
    }

    // MARK: Requests

    /// What a request for an avatar gave.
    enum AvatarFetch: Sendable {
        case image(CGImageBox)
        /// GitHub's stand-in for an email it doesn't know.
        case standIn
        /// A network error, a status other than 2xx, or no image.
        case failure
    }

    /// Downloads and decodes an avatar, off the main actor. The token goes
    /// only to the URL's own origin.
    @concurrent
    private static func fetch(_ url: URL, token: String?, session: URLSession, maximumPixels: Int) async -> AvatarFetch {
        var request = URLRequest(url: url)
        request.httpShouldHandleCookies = false
        if let token {
            request.setValue("token \(token)", forHTTPHeaderField: "Authorization")
        }
        do {
            let (data, response) = try await session.data(for: request, delegate: SameOriginAuthorization())
            guard let response = response as? HTTPURLResponse, (200..<300).contains(response.statusCode) else {
                logger.debug("An avatar didn't load: \((response as? HTTPURLResponse)?.statusCode ?? 0, privacy: .public)")
                return .failure
            }
            if GitHubAvatarStandIn.matches(etag: response.value(forHTTPHeaderField: "ETag"), body: data) {
                return .standIn
            }
            guard let image = downsample(data, maximumPixels: maximumPixels) else {
                return .failure
            }
            return .image(CGImageBox(image))
        } catch {
            logger.debug("An avatar didn't load: \(error.localizedDescription, privacy: .public)")
            return .failure
        }
    }

    /// Decodes and downsamples image data with ImageIO.
    static func downsample(_ data: Data, maximumPixels: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else {
            return nil
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: max(maximumPixels, 1),
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}

/// A CGImage in an object, for `NSCache`.
nonisolated final class CGImageBox: @unchecked Sendable {
    let image: CGImage?

    init(_ image: CGImage?) {
        self.image = image
    }
}

/// Where an image loader keeps the images it loaded.
nonisolated protocol ImageCache: Sendable {
    func object(forKey key: ImageKey) -> CGImageBox?
    func setObject(_ box: CGImageBox, forKey key: ImageKey)
    func removeAllObjects()
}

/// The loaders' cache in the app: an `NSCache` of at most `countLimit`
/// images, which lets them go when memory runs low (they load again).
nonisolated final class EvictingImageCache: ImageCache, @unchecked Sendable {
    /// Keyed by the URL, after the account's key and a space when it has one.
    private let cache = NSCache<NSString, CGImageBox>()

    init(countLimit: Int) {
        cache.countLimit = countLimit
    }

    func object(forKey key: ImageKey) -> CGImageBox? {
        cache.object(forKey: Self.string(key))
    }

    func setObject(_ box: CGImageBox, forKey key: ImageKey) {
        cache.setObject(box, forKey: Self.string(key))
    }

    func removeAllObjects() {
        cache.removeAllObjects()
    }

    private static func string(_ key: ImageKey) -> NSString {
        let url = key.url.absoluteString
        return (key.account.map { "\($0.key) \(url)" } ?? url) as NSString
    }
}

/// Shares one load per key between the views that ask for it.
actor InFlightLoads<Key: Hashable & Sendable, Value: Sendable> {
    private var tasks: [Key: Task<Value, Never>] = [:]

    func load(_ key: Key, _ operation: @escaping @Sendable () async -> Value) async -> Value {
        if let task = tasks[key] {
            return await task.value
        }
        let task = Task { await operation() }
        tasks[key] = task
        let result = await task.value
        tasks[key] = nil
        return result
    }
}

extension EnvironmentValues {
    /// Where avatars come from: monograms by default; each window sets its
    /// own loader.
    @Entry public var avatarLoader: any AvatarLoading = MonogramAvatarLoader()
}
