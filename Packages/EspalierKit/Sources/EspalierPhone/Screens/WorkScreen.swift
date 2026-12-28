// A piece of work as a whole: everything its branch changes, by folder, and
// its commits.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

enum WorkTab: Hashable {
    case files, commits
}

struct WorkScreen: View {
    let model: PhoneModel
    let link: LinkModel
    let work: WorkID
    @State private var tab = WorkTab.files
    @State private var isMenuOpen = false
    @State private var failure: LinkRequestFailure?
    @State private var position: String?
    @Environment(\.theme) private var theme

    var body: some View {
        let detail = link.details[work]
        let files = link.files(work)
        TimelineView(.periodic(from: .now, by: 20)) { _ in
            let now = model.now()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let detail {
                        WorkHeader(detail: detail, files: files, tab: $tab)
                            .padding(.horizontal, 22)
                            .id("header")
                        switch tab {
                        case .files: fileRows(files)
                        case .commits: CommitList(detail: detail, now: now) { model.path.append(.commit(work, sha: $0)) }
                        }
                    } else {
                        placeholder(now: now)
                            .id("placeholder")
                    }
                }
                .scrollTargetLayout()
                .padding(.top, 12)
                .padding(.bottom, 110)
            }
            // Rows that come and go above keep what's read in place.
            .scrollPosition(id: $position, anchor: .top)
        }
        .overlay(alignment: .bottom) {
            if tab == .files, !files.isEmpty {
                readButton(files)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            TopBar {
                _ = model.path.popLast()
            } middle: {
                WorkTitle(title: link.card(work)?.title ?? "Work", head: link.card(work)?.head)
            } trailing: {
                RoundButton("More", systemImage: "ellipsis") { isMenuOpen.toggle() }
            }
        }
        .menuCard(isOpen: $isMenuOpen, commands(files))
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
        .task(id: link.liveCount) { await refresh() }
        #if DEBUG
        .onAppear {
            isMenuOpen = Demo.name == "work-menu"
            tab = Demo.name == "commits" ? .commits : .files
        }
        #endif
        .sensoryFeedback(.success, trigger: files.filter { $0.mark == .viewed }.count) { old, new in
            new > old && new == files.count
        }
    }

    private func refresh() async {
        do {
            try await link.refresh(work)
            failure = nil
        } catch {
            if !Task.isCancelled {
                failure = error
            }
        }
    }

    private func commands(_ files: [WorkFile]) -> [MenuCommand] {
        let isAllViewed = files.allSatisfy { $0.mark == .viewed }
        return [
            files.isEmpty ? nil : MenuCommand(
                title: isAllViewed ? "Mark All Not Viewed" : "Mark All Viewed",
                systemImage: isAllViewed ? "circle" : "checkmark.circle"
            ) {
                for file in files where (file.mark == .viewed) == isAllViewed {
                    link.setViewed(!isAllViewed, work: work, file: file.id, contentID: file.contentID)
                }
            },
            link.card(work)?.head.map { head in
                MenuCommand(title: head.isDetached ? "Copy Commit ID" : "Copy Branch Name", systemImage: "square.on.square") {
                    UIPasteboard.general.string = head.name
                }
            },
        ].compactMap(\.self)
    }

    private func readButton(_ files: [WorkFile]) -> some View {
        let next = files.first { $0.mark != .viewed }
        return ZStack(alignment: .bottom) {
            BottomFade()
                .ignoresSafeArea(edges: .bottom)
            Button(next == nil ? "Read Again" : files.contains { $0.mark != .notViewed } ? "Keep Reading" : "Start Reading") {
                model.path.append(.reader(work, commit: nil, file: next?.id ?? files.first?.id))
            }
            .buttonStyle(.pillow)
            .padding(.horizontal, 16)
        }
    }

    // MARK: Files

    /// The files by folder: a flat run of rows, so thousands load as
    /// they're scrolled to.
    @ViewBuilder
    private func fileRows(_ files: [WorkFile]) -> some View {
        if files.isEmpty {
            CenteredMessage(title: "No Changes", message: "No differences from the base branch.", systemImage: "checkmark", tint: theme.added, tiles: .rise)
                .padding(.top, 48)
        }
        ForEach(FileGroup.rows(files)) { row in
            switch row {
            case .folder(let name):
                FolderHeader(name: name)
            case .file(let file, let isFirst, let isLast):
                FileRow(file: file, hasMark: true) {
                    model.path.append(.reader(work, commit: nil, file: file.id))
                } toggle: {
                    link.setViewed(file.mark != .viewed, work: work, file: file.id, contentID: file.contentID)
                }
                .padding(.top, isFirst ? 4 : 0)
                .padding(.bottom, isLast ? 4 : 0)
                .background(CardSlice(isFirst: isFirst, isLast: isLast))
                .padding(.horizontal, 14)
            }
        }
    }

    /// What there is before the Mac sends the files.
    @ViewBuilder
    private func placeholder(now: Date) -> some View {
        Group {
            switch failure {
            case .notFound:
                CenteredMessage(title: "Worktree Removed", message: "This worktree is no longer on your Mac.", systemImage: "questionmark.folder", tint: theme.orange, tiles: .fan)
            case .failed, .timedOut:
                CenteredMessage(title: "Couldn't Load Changes", message: "Your Mac couldn't send the files for this worktree.", systemImage: "exclamationmark.triangle", tint: theme.modified, tiles: .tumble) {
                    Button("Try Again") {
                        failure = nil
                        Task { await refresh() }
                    }
                    .buttonStyle(.quietCapsule)
                }
            case .notConnected, nil:
                if link.status == .live || link.status == .connecting {
                    ArcSpinner()
                        .frame(maxWidth: .infinity)
                        .padding(.top, 80)
                } else {
                    CenteredMessage(title: "Not Synced Yet", message: "Files will load once your Mac reconnects.", systemImage: "moon.zzz.fill", tint: theme.violet, tiles: .drop)
                }
            }
        }
        .padding(.top, 60)
    }
}

/// "14 files changed", what they're made of, and how much is viewed.
private struct WorkHeader: View {
    let detail: WorkDetail
    let files: [WorkFile]
    @Binding var tab: WorkTab
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            let stack = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 8))
            stack {
                Text(counted(files.count, "file") + " changed")
                    .font(PhoneFonts.text(27, .heavy, relativeTo: .title))
                    .tracking(-0.4)
                    .foregroundStyle(theme.text)
                    .contentTransition(.numericText())
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                CountPills(detail.counts)
            }
            if let summary {
                Text(summary)
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
                    .padding(.top, 2)
            }
            if !files.isEmpty {
                ViewedProgress(viewed: files.count { $0.mark == .viewed }, total: files.count)
                    .padding(.top, 13)
            }
            if detail.commitCount > 0 {
                SegmentedControl(label: "Show", segments: [("Files", .files), ("Commits", .commits)], selection: $tab)
                    .padding(.top, 16)
            }
        }
    }

    /// "3 commits and uncommitted changes since main".
    private var summary: String? {
        let commits = detail.commitCount > 0 ? counted(detail.commitCount, "commit") : nil
        guard let base = detail.baseName else {
            return detail.hasUncommittedChanges ? "Uncommitted changes" : nil
        }
        return switch (commits, detail.hasUncommittedChanges) {
        case (let commits?, true): "\(commits) and uncommitted changes since \(base)"
        case (let commits?, false): "\(commits) since \(base)"
        case (nil, true): "Uncommitted changes since \(base)"
        case (nil, false): "No changes since \(base)"
        }
    }
}

/// How many of the files are viewed.
struct ViewedProgress: View {
    let viewed: Int
    let total: Int
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            GeometryReader { space in
                ZStack(alignment: .leading) {
                    Capsule().fill(theme.line2)
                    Capsule()
                        .fill(theme.accent)
                        .frame(width: viewed == 0 ? 0 : max(5, space.size.width * CGFloat(viewed) / CGFloat(max(total, 1))))
                }
            }
            .frame(height: 5)
            Text("\(viewed) of \(total) viewed")
                .font(PhoneFonts.text(14, relativeTo: .footnote))
                .foregroundStyle(theme.text2)
                .contentTransition(.numericText())
                .fixedSize()
        }
        .motion(Motion.arrive, value: viewed)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(viewed) of \(total) viewed")
    }
}

/// A folder over its files' card.
struct FolderHeader: View {
    let name: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(name.isEmpty ? "Top Level" : name)
            .font(PhoneFonts.text(14, .semibold, relativeTo: .footnote))
            .foregroundStyle(theme.text2)
            .lineLimit(2)
            .truncationMode(.head)
            .padding(EdgeInsets(top: 13, leading: 20, bottom: 6, trailing: 20))
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityAddTraits(.isHeader)
    }
}

/// A changed file: its viewed mark, its status, its name, and its lines.
struct FileRow: View {
    let file: WorkFile
    /// Whether it can be marked viewed.
    let hasMark: Bool
    let open: () -> Void
    let toggle: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let isViewed = hasMark && file.mark == .viewed
        HStack(spacing: 0) {
            if hasMark {
                Button(action: toggle) {
                    ViewedCircle(isOn: isViewed)
                        .padding(.leading, 14)
                        .padding(.trailing, 11)
                        .frame(minHeight: 46)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .sensoryFeedback(.impact(weight: .light), trigger: isViewed)
                .accessibilityLabel("Viewed")
                .accessibilityValue(isViewed ? "On" : "Off")
            }
            Button(action: open) {
                let isTall = typeSize.isAccessibilitySize
                let stack = isTall ? AnyLayout(VStackLayout(alignment: .leading, spacing: 5)) : AnyLayout(HStackLayout(spacing: 8))
                HStack(spacing: 11) {
                    StatusTile(file.status)
                    stack {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(file.name)
                                .font(PhoneFonts.text(16, .semibold))
                                .foregroundStyle(theme.text)
                                .lineLimit(isTall ? 3 : 1)
                                .truncationMode(.middle)
                            if let note {
                                Text(note.text)
                                    .font(PhoneFonts.text(13, relativeTo: .footnote))
                                    .foregroundStyle(note.color)
                                    .lineLimit(isTall ? 3 : 1)
                                    .truncationMode(.head)
                            }
                        }
                        .opacity(isViewed ? 0.5 : 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        CountPills(additions: file.additions ?? 0, deletions: file.deletions ?? 0, spacing: 4)
                            .opacity(isViewed ? 0.6 : 1)
                    }
                }
                .padding(.leading, hasMark ? 0 : 14)
                .padding(.trailing, 15)
                .padding(.vertical, 7)
                .frame(minHeight: note == nil ? 46 : 54)
                .contentShape(.rect)
            }
            .buttonStyle(CardButtonStyle())
            .accessibilityElement(children: .combine)
        }
    }

    private var note: (text: String, color: ThemeColor)? {
        if hasMark, file.mark == .changedSince {
            ("Changed since viewed", theme.orange)
        } else if let old = file.oldPath {
            ("from \(old)", theme.text3)
        } else {
            nil
        }
    }
}

/// The work's commits, the newest first.
private struct CommitList: View {
    let detail: WorkDetail
    let now: Date
    let open: (String) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            ForEach(detail.commits) { commit in
                Button { open(commit.sha) } label: { row(commit) }
                    .buttonStyle(RowButtonStyle())
            }
        }
        .padding(.vertical, 5)
        .clipShape(.rect(cornerRadius: 22, style: .continuous))
        .card(radius: 22)
        .padding(.horizontal, 14)
        .padding(.top, 16)
        if detail.commitCount > detail.commits.count {
            Text("\(counted(detail.commitCount - detail.commits.count, "older commit")) not shown")
                .font(PhoneFonts.text(14, relativeTo: .footnote))
                .foregroundStyle(theme.text2)
                .frame(maxWidth: .infinity)
                .padding(.top, 14)
        }
    }

    private func row(_ commit: CommitSummary) -> some View {
        HStack(spacing: 11) {
            VStack(alignment: .leading, spacing: 2) {
                Text(commit.summary)
                    .font(PhoneFonts.text(16, .semibold))
                    .foregroundStyle(theme.text)
                    .lineLimit(2)
                Text("\(commit.authorName), \(RelativeWording.ago(commit.date, now: now))")
                    .font(PhoneFonts.text(14, relativeTo: .footnote))
                    .foregroundStyle(theme.text2)
                    .lineLimit(1)
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            if commit.isLocal {
                LocalPill()
            }
        }
        .padding(.horizontal, 17)
        .padding(.vertical, 11)
        .accessibilityElement(children: .combine)
    }
}

/// A commit that's nowhere but the Mac.
struct LocalPill: View {
    @Environment(\.theme) private var theme

    var body: some View {
        Label("Not Pushed", systemImage: "arrow.up")
            .labelStyle(PillLabelStyle())
            .foregroundStyle(theme.pillText(theme.accent))
            .background(theme.pillFill(theme.accent), in: .capsule)
            .fixedSize()
    }
}

private struct PillLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon.font(.system(size: 10.5, weight: .bold))
            configuration.title.font(PhoneFonts.text(13, .semibold, relativeTo: .footnote))
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 3)
    }
}
#endif
