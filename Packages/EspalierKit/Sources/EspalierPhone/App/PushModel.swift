// What the relay needs to push to this iPhone: its tokens from Apple, and
// whether notifications are allowed. The app target's delegate and
// ActivityKit feed it on iOS.

import EspalierLink
import Foundation
import Observation

@Observable
public final class PushModel {
    public enum Permission: Sendable, Equatable {
        case undecided, allowed, denied
    }

    public private(set) var permission: Permission?
    @ObservationIgnored private var known: [PushKind: Data] = [:]
    @ObservationIgnored private let environment = PushEnvironment.current
    /// Called when a token comes or goes.
    @ObservationIgnored var onChange: () -> Void = {}
    /// Reads the system's permission.
    @ObservationIgnored public var readPermission: () async -> Permission = { .denied }
    /// Asks the user for it.
    @ObservationIgnored public var requestPermission: () async -> Void = {}

    init() {}

    /// Every kind's token, or that there's none.
    var tokens: [PushToken] {
        PushKind.allCases.map { kind in
            let isAllowed = kind != .alert || permission != .denied
            return PushToken(kind: kind, token: isAllowed ? known[kind] : nil, environment: environment, topic: Bundle.main.bundleIdentifier ?? "")
        }
    }

    public func setToken(_ token: Data?, for kind: PushKind) {
        guard known[kind] != token else {
            return
        }
        known[kind] = token
        onChange()
    }

    /// Forgets a token that's no longer good, unless another took its place.
    func dropToken(_ token: Data, for kind: PushKind) {
        if known[kind] == token {
            setToken(nil, for: kind)
        }
    }

    public func refresh() async {
        let new = await readPermission()
        guard new != permission else {
            return
        }
        permission = new
        onChange()
    }

    /// Asks for permission.
    public func ask() async {
        await requestPermission()
        await refresh()
    }
}

/// Which of Apple's push servers this build's tokens are for.
nonisolated enum PushEnvironment {
    /// The one in the provisioning profile: a build from the App Store has
    /// none, and is production's.
    static let current: PushToken.Environment = {
        guard let profile = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"), let data = try? Data(contentsOf: profile) else {
            #if DEBUG
            return .sandbox
            #else
            return .production
            #endif
        }
        return environment(inProfile: data)
    }()

    /// Reads a profile: a property list inside a signature.
    static func environment(inProfile data: Data) -> PushToken.Environment {
        guard let start = data.range(of: Data("<?xml".utf8)), let end = data.range(of: Data("</plist>".utf8), in: start.lowerBound..<data.endIndex),
              let profile = try? PropertyListSerialization.propertyList(from: data[start.lowerBound..<end.upperBound], format: nil) as? [String: Any],
              let entitlements = profile["Entitlements"] as? [String: Any]
        else {
            return .production
        }
        return entitlements["aps-environment"] as? String == "development" ? .sandbox : .production
    }
}
