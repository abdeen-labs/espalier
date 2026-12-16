// A repository's branch colors (`BranchColors`), for the sidebar's dots and
// History's graph and tags, which must agree whether or not History has
// loaded.

import AppKit
import EspalierCore
import GitKit

extension BranchColors {
    /// The last colors made, and what they were made from: every sidebar
    /// row asks, so the colors are made once per change of the branches.
    @MainActor private static var cache: (key: Key, colors: BranchColors)?

    private struct Key: Equatable {
        var repository: ObjectIdentifier
        var revision: UInt64
        var accent: NSColor
        /// The theme, whose tones the colors are.
        var theme: ObjectIdentifier
    }

    /// The colors of `repository`'s branches.
    @MainActor
    static func of(_ repository: RepositoryModel) -> BranchColors {
        let state = repository.gitState
        // Touch the observed snapshots so SwiftUI's Observation tracking still
        // invalidates views when branches, tip, or remotes change, while
        // validating the cache in O(1) via `branchesRevision`.
        _ = state.branches.all.count
        _ = state.remotes.all.count
        let current = state.tip.branch?.name
        let key = Key(
            repository: ObjectIdentifier(repository),
            revision: state.branchesRevision,
            // Resolved, so a change of the accent color is a change.
            accent: Palette.accent.resolved(in: .light),
            theme: ObjectIdentifier(Theme.current)
        )
        if let cache, cache.key == key {
            return cache.colors
        }
        let colors = BranchColors(
            branches: state.branches.all.compactMap { $0.type == .local ? $0.name : nil },
            current: current,
            defaultBranch: state.branches.defaultBranch?.name,
            remoteNames: state.remotes.all.map(\.name)
        )
        cache = (key, colors)
        return colors
    }
}
