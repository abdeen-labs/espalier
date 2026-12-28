// What the reader draws in SwiftUI: a file's header, images, and what
// stands in for a diff.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

/// A file's header: its status, its name over its folder, and its lines.
struct ReaderHeader: View {
    let file: WorkFile
    let now: Date
    let isGone: Bool
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        HStack(spacing: 11) {
            StatusTile(file.status)
            VStack(alignment: .leading, spacing: 0) {
                Text(file.name)
                    .font(PhoneFonts.text(17.5, .bold, relativeTo: .headline))
                    .foregroundStyle(theme.text)
                    .truncationMode(.middle)
                Text(detail)
                    .font(PhoneFonts.text(13.5, relativeTo: .footnote))
                    .foregroundStyle(theme.text3)
                    .truncationMode(.head)
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            // Large text leaves the width to the name.
            if !typeSize.isAccessibilitySize {
                CountPills(additions: file.additions ?? 0, deletions: file.deletions ?? 0, spacing: 4)
            }
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 13)
        // It stays on the screen, over the code.
        .dynamicTypeSize(...DynamicTypeSize.accessibility2)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    private var detail: String {
        if isGone {
            return "No longer modified"
        }
        let place = if let old = file.oldPath { "from \(old)" } else { file.folder.isEmpty ? "Top level" : file.folder }
        guard !typeSize.isAccessibilitySize, file.isUncommitted, let changed = file.changedAt else {
            return place
        }
        return "\(place), changed \(RelativeWording.ago(changed, now: now))"
    }
}

/// A diff on its way.
struct DiffLoading: View {
    var body: some View {
        ArcSpinner(size: 24)
            .frame(maxWidth: .infinity)
            .padding(.top, 60)
    }
}

struct DiffFailure: View {
    let failure: LinkRequestFailure
    let isLive: Bool
    let retry: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        DiffNote(title: title, message: message) {
            if failure != .notConnected, failure != .notFound {
                Button("Try Again", action: retry)
                    .buttonStyle(.quietCapsule)
            }
        }
    }

    private var title: String {
        switch failure {
        case .notConnected: "Not synced yet"
        case .notFound: "File not found"
        case .failed, .timedOut: "Couldn't load diff"
        }
    }

    private var message: String {
        switch failure {
        case .notConnected: "This diff will load once your Mac reconnects."
        case .notFound: "This file is no longer in the changed files on your Mac."
        case .failed: "Git failed to generate this diff on your Mac."
        case .timedOut: "Your Mac took too long to respond."
        }
    }
}

/// A line and a sentence in place of a diff.
struct DiffNote<Accessory: View>: View {
    let title: String
    let message: String?
    @ViewBuilder let accessory: Accessory
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 3) {
            Text(title)
                .font(PhoneFonts.text(16.5, .bold))
                .foregroundStyle(theme.text)
            if let message {
                Text(message)
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
            accessory
                .padding(.top, 12)
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
        .padding(.top, 30)
        .padding(.bottom, 26)
    }
}

/// A diff without lines to show: one that isn't text, or whose text didn't
/// change.
struct OtherDiff: View {
    let diff: FileDiff
    let file: WorkFile
    let width: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        switch diff.content {
        case .text:
            DiffNote(title: unchangedText, message: nil) { EmptyView() }
        case .image(let image):
            ImageDiffView(image: image, width: width)
        case .binary:
            DiffNote(title: "Binary file", message: file.status == .added ? "New binary file. No text diff available." : "Binary file changed. No text diff available.") { EmptyView() }
        case .submodule(let old, let new):
            submodule(old, new)
        case .tooLarge:
            DiffNote(title: "Diff too large", message: "View this file in Espalier on your Mac.") { EmptyView() }
        case .unrenderable:
            DiffNote(title: "Diff unavailable", message: "Espalier couldn't parse Git's diff output for this file.") { EmptyView() }
        }
    }

    private var unchangedText: String {
        switch file.status {
        case .renamed, .copied: "\(file.status.name) without changes"
        case .added, .deleted: "Empty file"
        case .modified, .conflicted: "No content changes"
        }
    }

    private func submodule(_ old: String?, _ new: String?) -> some View {
        DiffNote(title: old == nil ? "Submodule added" : new == nil ? "Submodule removed" : "Submodule updated", message: nil) {
            HStack(spacing: 8) {
                if let old {
                    commit(old, theme.deleted)
                }
                if old != nil, new != nil {
                    Image(systemName: "arrow.right")
                        .font(.system(size: 13, weight: .bold))
                        .foregroundStyle(theme.text3)
                        .accessibilityLabel("to")
                }
                if let new {
                    commit(new, theme.added)
                }
            }
        }
    }

    private func commit(_ sha: String, _ color: ThemeColor) -> some View {
        Text(sha.prefix(7))
            .codeFont(13, weight: 600, relativeTo: .footnote)
            .foregroundStyle(color)
            .padding(.horizontal, 9)
            .padding(.vertical, 3)
            .background(color.alpha(0.19, 0.19), in: .capsule)
    }
}

/// An image's sides, the old over the new, each on a checkerboard that
/// shows what's transparent.
private struct ImageDiffView: View {
    let image: ImageDiffContent
    let width: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let old = image.old {
                side(image.new == nil ? "Deleted" : "Before", old, theme.deleted)
            }
            if let new = image.new {
                side(image.old == nil ? "Added" : "After", new, theme.added)
            }
            if image.old == nil, image.new == nil {
                DiffNote(title: "Image preview unavailable", message: nil) { EmptyView() }
            }
        }
        .padding(15)
    }

    @ViewBuilder
    private func side(_ title: String, _ data: Data, _ color: ThemeColor) -> some View {
        let picture = UIImage(data: data)
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 7) {
                Text(title)
                    .font(PhoneFonts.text(14, .semibold, relativeTo: .footnote))
                    .foregroundStyle(color)
                if let picture {
                    Text("\(Int(picture.size.width * picture.scale)) \u{00D7} \(Int(picture.size.height * picture.scale))")
                        .font(PhoneFonts.text(14, relativeTo: .footnote))
                        .foregroundStyle(theme.text3)
                }
            }
            if let picture {
                let room = width - 30
                let natural = CGSize(width: max(1, picture.size.width * picture.scale / 2), height: max(1, picture.size.height * picture.scale / 2))
                let scale = min(1, room / natural.width, 420 / natural.height)
                Image(uiImage: picture)
                    .resizable()
                    .interpolation(natural.width < 40 ? .none : .high)
                    .frame(width: natural.width * scale, height: natural.height * scale)
                    .background(Checkerboard())
                    .clipShape(.rect(cornerRadius: 10, style: .continuous))
                    .overlay { RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(theme.line2, lineWidth: 1) }
                    .frame(maxWidth: .infinity)
                    .accessibilityLabel(title)
            } else {
                Text("Preview unavailable.")
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
        }
    }
}

private struct Checkerboard: View {
    @Environment(\.theme) private var theme

    var body: some View {
        Canvas { context, size in
            let side: CGFloat = 8
            context.fill(Path(CGRect(origin: .zero, size: size)), with: .style(theme.card))
            var squares = Path()
            for row in 0...Int(size.height / side) {
                for column in 0...Int(size.width / side) where (row + column).isMultiple(of: 2) {
                    squares.addRect(CGRect(x: CGFloat(column) * side, y: CGFloat(row) * side, width: side, height: side))
                }
            }
            context.fill(squares, with: .style(theme.field))
        }
    }
}
#endif
