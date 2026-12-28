// The reader's page: every file's card, one under another. Only the cards
// and tiles near the screen exist, and what's read stays put whatever loads
// or changes around it.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

/// Moves the reader's page from the views around it.
final class ReaderController {
    fileprivate weak var view: DiffScrollView?

    func go(to file: FileID) {
        view?.go(to: file)
    }

    #if DEBUG
    /// The one on screen, for the demo's scroll meter.
    static weak var last: ReaderController?

    init() {
        Self.last = self
    }

    var scrollView: UIScrollView? { view }
    #endif
}

struct DiffScroll: UIViewRepresentable {
    let model: ReaderModel
    let controller: ReaderController
    let sections: [ReaderSection]
    let theme: Theme
    let now: Date
    /// Whether the Mac is there, which says what a failure means.
    let isLive: Bool
    let bottomInset: CGFloat
    @ScaledMetric(relativeTo: .footnote) private var fontSize: CGFloat = 12.6
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize

    func makeUIView(context: Context) -> DiffScrollView {
        let view = DiffScrollView(model: model)
        controller.view = view
        return view
    }

    func updateUIView(_ view: DiffScrollView, context: Context) {
        controller.view = view
        view.bottomInset = bottomInset
        view.show(sections, DiffScrollView.Setting(
            style: DiffStyle(theme: theme, isDark: colorScheme == .dark), fontSize: min(fontSize, 26), typeSize: typeSize, now: now, isLive: isLive
        ))
    }
}

final class DiffScrollView: UIScrollView, UIScrollViewDelegate {
    /// What the page is drawn with.
    struct Setting: Equatable {
        var style: DiffStyle
        var fontSize: CGFloat
        var typeSize: DynamicTypeSize
        var now: Date
        var isLive: Bool
    }

    /// A file on the page.
    private struct Card {
        var section: ReaderSection
        /// Its code, laid out: for the version, width, and look they were
        /// made for.
        var renderer: DiffRenderer?
        /// The content and metrics `renderer` is of, or is being made of.
        var contentID: String?
        var metrics: CodeMetrics?
        /// What it shows instead of code.
        var view: AnyView?
        var bodyHeight: CGFloat = 0
    }

    private let model: ReaderModel
    /// What the bar at the bottom covers.
    var bottomInset: CGFloat = 0 {
        didSet {
            if bottomInset != oldValue {
                contentInset.bottom = bottomInset
                verticalScrollIndicatorInsets.bottom = bottomInset
                relayout(headerHeight: layout.headerHeight)
            }
        }
    }
    private var setting: Setting?
    private var cards: [Card] = []
    private var layout = ReaderLayout(headerHeight: 0, bodyHeights: [])
    private var views: [FileID: DiffCardView] = [:]
    private var spareViews: [DiffCardView] = []
    private var making: [FileID: Task<Void, Never>] = [:]
    private var laidOutWidth: CGFloat = 0
    private var place: ReadingPlace?
    /// The file to be at once the page is laid out.
    private var target: FileID?
    private var isPlacing = false
    private var lastOffset: CGFloat = 0
    private let measuring = UIHostingController(rootView: AnyView(EmptyView()))
    private let laying = DispatchQueue(label: "dev.abdeen.espalier.ios.lines", qos: .userInitiated)

    /// Between the cards and the screen's sides.
    static let margin: CGFloat = 10
    private static let curve = UICubicTimingParameters(controlPoint1: CGPoint(x: 0.2, y: 0), controlPoint2: CGPoint(x: 0, y: 1))

    init(model: ReaderModel) {
        self.model = model
        target = model.current
        super.init(frame: .zero)
        delegate = self
        alwaysBounceVertical = true
        contentInsetAdjustmentBehavior = .never
        backgroundColor = .clear
        // A card's text can be selected while the page still scrolls.
        delaysContentTouches = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("Made in code")
    }

    private var cardWidth: CGFloat { max(0, bounds.width - 2 * Self.margin) }

    // MARK: What it shows

    func show(_ sections: [ReaderSection], _ setting: Setting) {
        let old = self.setting
        self.setting = setting
        let isRestyled = old?.style != setting.style || old?.fontSize != setting.fontSize || old?.typeSize != setting.typeSize
        if !isRestyled, cards.map(\.section) == sections, old?.isLive == setting.isLive {
            if old?.now != setting.now {
                views.forEach { file, view in
                    if let index = cards.firstIndex(where: { $0.section.id == file }) {
                        setHeader(index, view)
                    }
                }
            }
            return
        }
        var known = Dictionary(cards.map { ($0.section.id, $0) }) { first, _ in first }
        cards = sections.map { section in
            guard var card = known.removeValue(forKey: section.id) else {
                return Card(section: section)
            }
            card.section = section
            return card
        }
        for (file, task) in making where !sections.contains(where: { $0.id == file }) {
            task.cancel()
            making[file] = nil
        }
        rebuild(isRestyled: isRestyled)
    }

    /// Makes what each card shows, and lays the page out around the place
    /// it's read at.
    private func rebuild(isRestyled: Bool) {
        guard let setting, cardWidth > 0 else {
            return
        }
        for index in cards.indices {
            build(index, setting, isRestyled: isRestyled)
        }
        relayout(headerHeight: isRestyled || layout.headerHeight == 0 ? measureHeader(setting) : layout.headerHeight)
        for (file, view) in views {
            if let index = cards.firstIndex(where: { $0.section.id == file }) {
                fill(view, index, setting)
            }
        }
    }

    private func build(_ index: Int, _ setting: Setting, isRestyled: Bool) {
        let section = cards[index].section
        guard let diff = section.diff else {
            cards[index].renderer = nil
            cards[index].contentID = nil
            showView(index, notice(section))
            return
        }
        guard case .text(let content) = diff.content, !content.hunks.isEmpty else {
            cards[index].renderer = nil
            if cards[index].contentID != diff.contentID || isRestyled || cards[index].view == nil {
                cards[index].contentID = diff.contentID
                showView(index, AnyView(OtherDiff(diff: diff, file: section.file, width: cardWidth)))
            }
            return
        }
        let columns = DiffColumns(fontSize: setting.fontSize, lastNumber: content.lastNumber)
        let metrics = CodeMetrics(fontSize: setting.fontSize, width: cardWidth - columns.code - DiffColumns.trailing)
        if cards[index].contentID == diff.contentID, cards[index].metrics == metrics {
            if let renderer = cards[index].renderer, renderer.style != setting.style {
                cards[index].renderer = DiffRenderer(rows: renderer.rows, style: setting.style, columns: columns)
            }
            return
        }
        cards[index].contentID = diff.contentID
        cards[index].metrics = metrics
        if cards[index].renderer == nil {
            showView(index, notice(section))
        }
        let file = section.id
        making[file]?.cancel()
        making[file] = Task {
            let rows = await DiffRows.make(content, metrics)
            guard !Task.isCancelled else {
                return
            }
            making[file] = nil
            took(rows, columns, file, contentID: diff.contentID)
        }
    }

    /// A file's rows are ready.
    private func took(_ rows: DiffRows, _ columns: DiffColumns, _ file: FileID, contentID: String) {
        guard let setting, let index = cards.firstIndex(where: { $0.section.id == file }),
              cards[index].contentID == contentID, cards[index].metrics == rows.metrics
        else {
            return
        }
        // Where it's read, in the version that's going.
        keepPlace()
        cards[index].renderer = DiffRenderer(rows: rows, style: setting.style, columns: columns)
        cards[index].view = nil
        cards[index].bodyHeight = rows.height
        relayout(headerHeight: layout.headerHeight)
        if let view = views[file] {
            fill(view, index, setting)
            setNeedsLayout()
            layoutIfNeeded()
        }
    }

    private func showView(_ index: Int, _ view: AnyView) {
        cards[index].view = view
        cards[index].bodyHeight = measure(view)
    }

    private func themed(_ view: some View) -> AnyView {
        guard let setting else {
            return AnyView(view)
        }
        return AnyView(view
            .environment(\.theme, setting.style.theme)
            .environment(\.colorScheme, setting.style.isDark ? .dark : .light)
            .environment(\.dynamicTypeSize, setting.typeSize))
    }

    private func measure(_ view: some View) -> CGFloat {
        measuring.rootView = themed(view)
        return measuring.sizeThatFits(in: CGSize(width: cardWidth, height: .greatestFiniteMagnitude)).height.rounded(.up)
    }

    private func measureHeader(_ setting: Setting) -> CGFloat {
        let file = WorkFile(id: FileID(rawValue: ""), path: "Folder/Name.swift", status: .modified, additions: 1, deletions: 1, contentID: "")
        return measure(ReaderHeader(file: file, now: setting.now, isGone: false)) + 1
    }

    /// What a file shows until its diff is here.
    private func notice(_ section: ReaderSection) -> AnyView {
        let lines = CGFloat((section.file.additions ?? 0) + (section.file.deletions ?? 0) + 6)
        let height = min(max(lines * (setting?.fontSize ?? 12.6) * 1.59, 160), 2400)
        switch section.state {
        case .idle, .loading:
            return AnyView(DiffLoading().frame(height: height, alignment: .top))
        case .failed(let failure):
            return AnyView(DiffFailure(failure: failure, isLive: setting?.isLive ?? false) { [model] in
                model.retry(section.id)
            })
        }
    }

    // MARK: Where it's read

    private func keepPlace() {
        guard let index = layout.card(at: contentOffset.y), cards.indices.contains(index) else {
            return
        }
        place = ReadingPlace(
            file: cards[index].section.id, offset: contentOffset.y - layout.tops[index], header: layout.headerHeight, rows: cards[index].renderer?.rows
        )
    }

    private func relayout(headerHeight: CGFloat) {
        layout = ReaderLayout(headerHeight: headerHeight, bodyHeights: cards.map(\.bodyHeight))
        isPlacing = true
        contentSize = CGSize(width: bounds.width, height: pageHeight)
        if let target, let index = cards.firstIndex(where: { $0.section.id == target }) {
            // At the file it opens at, until the page is moved by hand.
            contentOffset.y = clamped(top(of: index))
        } else if let place, let index = cards.firstIndex(where: { $0.section.id == place.file }) {
            let offset = place.offset(in: cards[index].renderer?.rows, height: layout.cardHeight(index))
            contentOffset.y = clamped(layout.tops[index] + offset)
        } else {
            contentOffset.y = clamped(contentOffset.y)
        }
        isPlacing = false
        keepPlace()
        setNeedsLayout()
    }

    /// The page's height: the last file can come to the top of the screen
    /// too, where it's the one read and marked.
    private var pageHeight: CGFloat {
        max(layout.height, (layout.tops.last ?? 0) + bounds.height - contentInset.bottom)
    }

    private var furthestOffset: CGFloat {
        max(0, pageHeight + contentInset.bottom - bounds.height)
    }

    private func clamped(_ offset: CGFloat) -> CGFloat {
        // A drag past an end stays past it.
        guard !isDragging, !isDecelerating else {
            return offset
        }
        return min(max(offset, 0), furthestOffset)
    }

    /// The offset that shows a card from its top.
    private func top(of index: Int) -> CGFloat {
        index == 0 ? 0 : layout.tops[index]
    }

    func go(to file: FileID) {
        guard let index = cards.firstIndex(where: { $0.section.id == file }) else {
            return
        }
        target = nil
        // It stops a flick.
        setContentOffset(contentOffset, animated: false)
        let end = min(max(top(of: index), 0), furthestOffset)
        let distance = end - contentOffset.y
        guard !UIAccessibility.isReduceMotionEnabled else {
            contentOffset.y = end
            return arrived(file)
        }
        // A far one starts near.
        let run = bounds.height * 0.5
        if abs(distance) > run {
            contentOffset.y = end - (distance > 0 ? run : -run)
            layoutIfNeeded()
        }
        let animator = UIViewPropertyAnimator(duration: 0.32, timingParameters: Self.curve)
        animator.addAnimations {
            self.contentOffset.y = end
            self.layoutIfNeeded()
        }
        animator.addCompletion { _ in self.arrived(file) }
        animator.startAnimation()
    }

    private func arrived(_ file: FileID) {
        keepPlace()
        if let view = views[file] {
            UIAccessibility.post(notification: .layoutChanged, argument: view)
        }
    }

    // MARK: Scrolling

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        target = nil
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        if !isPlacing {
            keepPlace()
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.width != laidOutWidth {
            laidOutWidth = bounds.width
            for index in cards.indices where cards[index].renderer == nil {
                cards[index].contentID = nil
            }
            rebuild(isRestyled: false)
        }
        guard !cards.isEmpty, cardWidth > 0, layout.tops.count == cards.count else {
            return
        }
        UIView.performWithoutAnimation {
            layOutCards()
        }
        report()
    }

    private func layOutCards() {
        guard let setting else {
            return
        }
        // Half a screen beyond each end, where the page goes next.
        let extra = bounds.height * 0.6
        let top = contentOffset.y - extra
        let bottom = contentOffset.y + bounds.height + extra
        let near = layout.cards(from: top, to: bottom)
        let files = Set(near.map { cards[$0].section.id })
        for (file, view) in views where !files.contains(file) {
            view.removeFromSuperview()
            view.prepareForReuse()
            views[file] = nil
            if spareViews.count < 4 {
                spareViews.append(view)
            }
        }
        for index in near {
            let file = cards[index].section.id
            let view = views[file] ?? spareViews.popLast() ?? DiffCardView()
            let isNew = views[file] == nil
            view.frame = CGRect(x: Self.margin, y: layout.tops[index], width: cardWidth, height: layout.cardHeight(index))
            if isNew {
                views[file] = view
                addSubview(view)
                fill(view, index, setting)
            }
            let bodyTop = layout.tops[index] + layout.headerHeight
            view.layOut(
                headerTop: layout.headerTop(index, screenTop: contentOffset.y), headerHeight: layout.headerHeight,
                bodyHeight: cards[index].bodyHeight, visible: (top - bodyTop)...(bottom - bodyTop)
            )
        }
        accessibilityElements = near.compactMap { views[cards[$0].section.id] }
        prepare(near)
    }

    private func fill(_ view: DiffCardView, _ index: Int, _ setting: Setting) {
        let file = cards[index].section.id
        view.show(file, style: setting.style)
        view.onHeaderTap = { [weak self] in self?.go(to: file) }
        setHeader(index, view)
        if let renderer = cards[index].renderer {
            view.setBody(.code(renderer))
        } else if let body = cards[index].view {
            view.setBody(.view(themed(body)))
        }
    }

    private func setHeader(_ index: Int, _ view: DiffCardView) {
        guard let setting else {
            return
        }
        let section = cards[index].section
        view.setHeader(themed(ReaderHeader(file: section.file, now: setting.now, isGone: section.isGone)))
    }

    /// Lays out the lines the page scrolls to next, off the main thread.
    private func prepare(_ near: Range<Int>) {
        let isDown = contentOffset.y >= lastOffset
        guard abs(contentOffset.y - lastOffset) > 40 else {
            return
        }
        lastOffset = contentOffset.y
        let start = isDown ? contentOffset.y + bounds.height * 1.6 : contentOffset.y - bounds.height * 1.8
        let end = start + bounds.height * 1.2
        for index in layout.cards(from: start, to: end) {
            guard let renderer = cards[index].renderer else {
                continue
            }
            let bodyTop = layout.tops[index] + layout.headerHeight
            laying.async {
                renderer.prepare(renderer.rows(from: start - bodyTop, to: end - bodyTop))
            }
        }
    }

    #if DEBUG
    /// Selects a few lines of the file at the top.
    func selectForDemo() {
        guard let file = model.current, let code = views[file]?.codeView else {
            return
        }
        _ = code.becomeFirstResponder()
        for case let display as UITextSelectionDisplayInteraction in code.interactions {
            display.isActivated = true
        }
        code.selectedTextRange = code.position(from: code.beginningOfDocument, offset: 44).flatMap { start in
            code.position(from: start, offset: 260).flatMap { code.textRange(from: start, to: $0) }
        }
    }
    #endif

    /// Tells the model what's on screen.
    private func report() {
        let shown = layout.cards(from: contentOffset.y + 1, to: contentOffset.y + bounds.height - contentInset.bottom)
        let files = shown.map { cards[$0].section.id }
        // Not in the middle of a layout: it may change what's shown.
        DispatchQueue.main.async { [model] in
            model.show(files)
        }
    }
}

extension TextDiffContent {
    /// The greatest line number in it.
    nonisolated var lastNumber: Int {
        hunks.reduce(0) { most, hunk in
            let last = hunk.lines.suffix(200)
            return max(most, last.reduce(0) { max($0, $1.newNumber ?? 0, $1.oldNumber ?? 0) })
        }
    }
}
#endif
