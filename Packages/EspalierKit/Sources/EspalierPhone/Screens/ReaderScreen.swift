// The diff reader: a piece of work's files, or a commit's, as one page.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

struct ReaderScreen: View {
    let model: PhoneModel
    let link: LinkModel
    let work: WorkID
    /// The commit read, instead of the work as a whole.
    let sha: String?
    /// The file it opens at.
    let start: FileID?
    @State private var reader: ReaderModel?
    @State private var controller = ReaderController()
    @State private var isMenuOpen = false
    @State private var failure: LinkRequestFailure?
    @State private var barHeight: CGFloat = 0
    @State private var viewedCount = 0
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack(alignment: .bottom) {
            if let reader {
                TimelineView(.periodic(from: .now, by: 20)) { _ in
                    DiffScroll(
                        model: reader, controller: controller, sections: reader.sections, theme: theme, now: model.now(),
                        isLive: link.status == .live, bottomInset: barHeight
                    )
                    .ignoresSafeArea(edges: .bottom)
                }
                bottomBar(reader)
            } else if failure != nil {
                CenteredMessage(
                    title: "Not Synced Yet", message: "Diffs will load once your Mac reconnects.", systemImage: "moon.zzz.fill", tint: theme.violet, tiles: .drop
                )
                .frame(maxHeight: .infinity)
            } else {
                ArcSpinner()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            TopBar(hasFade: false) {
                _ = model.path.popLast()
            } middle: {
                WorkTitle(title: link.card(work)?.title ?? "Changes", head: link.card(work)?.head)
            } trailing: {
                RoundButton("More", systemImage: "ellipsis") { isMenuOpen.toggle() }
            }
        }
        .menuCard(isOpen: $isMenuOpen, commands)
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
        .task(id: link.liveCount) { await load() }
        .onChange(of: files) { _, files in
            if let files {
                open(files)
            }
        }
        .sensoryFeedback(.impact(weight: .medium), trigger: viewedCount)
    }

    /// The work's files; a commit's never change.
    private var files: [WorkFile]? {
        sha == nil && link.details[work] != nil ? link.files(work) : nil
    }

    private func open(_ files: [WorkFile]) {
        if let reader {
            reader.update(files)
        } else {
            let source: any ReaderSource = sha.map { CommitSource(link: link, work: work, sha: $0) } ?? WorkSource(link: link, work: work)
            reader = ReaderModel(source: source, files: files, start: start)
            reader?.load()
        }
    }

    private func load() async {
        reader?.retry()
        if let sha {
            guard reader == nil else {
                return
            }
            do {
                open(FileGroup.ordered(try await link.commit(work, sha: sha).files))
            } catch {
                failure = error
            }
            return
        }
        if let files {
            open(files)
        }
        do {
            try await link.refresh(work)
        } catch {
            failure = error
        }
    }

    private var commands: [MenuCommand] {
        guard let section = reader?.currentSection else {
            return []
        }
        return [
            reader?.hasMarks != true ? nil : section.file.mark == .viewed
                ? MenuCommand(title: "Mark Not Viewed", systemImage: "circle") { reader?.markNotViewed() }
                : MenuCommand(title: "Mark Viewed", systemImage: "checkmark.circle") { markViewed() },
            MenuCommand(title: "Copy Path", systemImage: "square.on.square") { UIPasteboard.general.string = section.file.path },
        ].compactMap(\.self)
    }

    private func markViewed() {
        guard let reader else {
            return
        }
        viewedCount += 1
        if let next = reader.markViewed() {
            controller.go(to: next)
        }
    }

    // MARK: The bar

    private func bottomBar(_ reader: ReaderModel) -> some View {
        VStack(spacing: 10) {
            if let section = reader.currentSection, section.newer != nil {
                newVersion(section)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            HStack(spacing: 9) {
                RoundButton("Previous File", systemImage: "chevron.up", side: 52) { move(reader, -1) }
                    .disabled(reader.neighbor(-1) == nil)
                middle(reader)
                    .frame(maxWidth: .infinity)
                RoundButton("Next File", systemImage: "chevron.down", side: 52) { move(reader, 1) }
                    .disabled(reader.neighbor(1) == nil)
            }
        }
        .padding(.horizontal, 15)
        .padding(.top, 24)
        .background {
            BottomFade(height: nil, solid: 0.42)
                .ignoresSafeArea(edges: .bottom)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height + $0.safeAreaInsets.bottom } action: { barHeight = $0 }
        .motion(Motion.arrive, value: reader.currentSection?.newer != nil)
    }

    private func move(_ reader: ReaderModel, _ offset: Int) {
        if let file = reader.neighbor(offset) {
            controller.go(to: file)
        }
    }

    @ViewBuilder
    private func middle(_ reader: ReaderModel) -> some View {
        let sections = reader.sections
        if !reader.hasMarks {
            let place = (sections.firstIndex { $0.id == reader.current } ?? 0) + 1
            Text("\(place) of \(sections.count)")
                .font(PhoneFonts.text(17, .bold))
                .foregroundStyle(theme.text2)
                .contentTransition(.numericText())
                .motion(Motion.leave, value: place)
        } else if sections.allSatisfy({ $0.file.mark == .viewed || $0.isGone }) {
            Button("Done") { _ = model.path.popLast() }
                .buttonStyle(.pillow)
        } else if reader.currentSection?.file.mark == .viewed {
            Button { reader.markNotViewed() } label: {
                Label("Viewed", systemImage: "checkmark")
                    .labelStyle(TightLabelStyle())
            }
            .buttonStyle(.quietPillow)
            .accessibilityHint("Marks this file as not viewed")
        } else {
            Button("Mark Viewed", action: markViewed)
                .buttonStyle(.pillow)
        }
    }

    private func newVersion(_ section: ReaderSection) -> some View {
        HStack(spacing: 12) {
            Text("\(section.file.name) changed")
                .font(PhoneFonts.text(15.5, .semibold))
                .foregroundStyle(theme.text)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Show") { reader?.showNewer(section.id) }
                .buttonStyle(PillowButtonStyle(kind: .quiet, height: 36, fills: false))
                .accessibilityLabel("Show updated diff")
        }
        .padding(.leading, 18)
        .padding(.trailing, 9)
        .padding(.vertical, 8)
        .floatingCard(radius: 28)
    }
}

/// A symbol close to its title.
struct TightLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 7) {
            configuration.icon.font(.system(size: 14, weight: .bold))
            configuration.title
        }
    }
}
#endif
