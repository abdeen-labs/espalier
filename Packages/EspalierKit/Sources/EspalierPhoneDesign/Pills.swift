// The small pieces the app and its widgets both draw: a branch's candy pill,
// line counts, and a file's status tile.

import EspalierLink
import EspalierPhoneData
import SwiftUI

/// A branch's name on a pill in its color, or a detached HEAD's commit in
/// gray, without one.
public struct BranchPill: View {
    private let head: WorkHead
    private let size: CGFloat
    @Environment(\.theme) private var theme

    public init(_ head: WorkHead, size: CGFloat = 13.5) {
        self.head = head
        self.size = size
    }

    public var body: some View {
        if head.isDetached {
            Text(head.name)
                .codeFont(size, relativeTo: .footnote)
                .foregroundStyle(theme.text3)
                .lineLimit(1)
                .padding(.vertical, 3)
                .accessibilityLabel("Detached at \(head.name)")
        } else {
            branch
        }
    }

    private var branch: some View {
        let tone = theme.tone(head.tone)
        return Text(head.name)
            .font(PhoneFonts.text(size, .semibold, relativeTo: .footnote))
            .foregroundStyle(theme.pillText(tone))
            .lineLimit(1)
            .truncationMode(.middle)
            .padding(.horizontal, size * 0.74)
            .padding(.vertical, 3)
            .background(theme.pillFill(tone), in: .capsule)
            .accessibilityLabel("Branch \(head.name)")
    }
}

/// Lines added and deleted, each on its pill; none for zero.
public struct CountPills: View {
    private let additions: Int
    private let deletions: Int
    private let size: CGFloat
    private let spacing: CGFloat
    @Environment(\.theme) private var theme

    public init(additions: Int, deletions: Int, size: CGFloat = 12.5, spacing: CGFloat = 5) {
        self.additions = additions
        self.deletions = deletions
        self.size = size
        self.spacing = spacing
    }

    public init(_ counts: ChangeCounts, size: CGFloat = 12.5, spacing: CGFloat = 5) {
        self.init(additions: counts.additions, deletions: counts.deletions, size: size, spacing: spacing)
    }

    public var body: some View {
        HStack(spacing: spacing) {
            if additions > 0 {
                pill("+\(additions)", theme.added)
            }
            if deletions > 0 {
                pill("\u{2212}\(deletions)", theme.deleted)
            }
        }
        .fixedSize()
        .accessibilityElement()
        .accessibilityLabel(label)
        .accessibilityHidden(additions == 0 && deletions == 0)
    }

    private var label: String {
        [
            additions > 0 ? counted(additions, "line") + " added" : nil,
            deletions > 0 ? counted(deletions, "line") + " deleted" : nil,
        ].compactMap(\.self).joined(separator: ", ")
    }

    private func pill(_ text: String, _ color: ThemeColor) -> some View {
        Text(text)
            .codeFont(size, weight: 600, relativeTo: .footnote)
            .foregroundStyle(color)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(color.alpha(0.19, 0.19), in: .capsule)
    }
}

/// What happened to a file: its letter on a tile in the status's color.
public struct StatusTile: View {
    private let status: FileStatus
    @ScaledMetric(relativeTo: .footnote) private var side: CGFloat = 23
    @Environment(\.theme) private var theme

    public init(_ status: FileStatus) {
        self.status = status
    }

    public var body: some View {
        let color = theme.status(status)
        Text(status.rawValue)
            .codeFont(12.5, weight: 700, relativeTo: .footnote)
            .foregroundStyle(color)
            .frame(width: side, height: side)
            .background(color.alpha(0.2, 0.26), in: .rect(cornerRadius: side * 0.3, style: .continuous))
            .accessibilityLabel(status.name)
    }
}

extension FileStatus {
    nonisolated public var name: String {
        switch self {
        case .added: "Added"
        case .modified: "Modified"
        case .deleted: "Deleted"
        case .renamed: "Renamed"
        case .copied: "Copied"
        case .conflicted: "Conflicted"
        }
    }
}
