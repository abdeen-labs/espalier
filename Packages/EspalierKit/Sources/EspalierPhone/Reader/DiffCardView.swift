// A file's card in the reader: its header, which stays at the top of the
// screen while the file is read, and its body, drawn in tiles as they come
// near the screen. Its code can be selected.

#if os(iOS)
import EspalierLink
import EspalierPhoneDesign
import SwiftUI
import UIKit

/// What a card shows under its header.
enum CardBody {
    case code(DiffRenderer)
    /// Anything but code, in SwiftUI.
    case view(AnyView)
}

/// A stretch of a card's rows.
private final class DiffTile: UIView {
    var renderer: DiffRenderer?
    /// Where it starts in the rows.
    var top: CGFloat = 0
    private var elements: [Any]?

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        isUserInteractionEnabled = false
        contentMode = .redraw
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("Made in code")
    }

    func show(_ renderer: DiffRenderer, top: CGFloat) {
        guard self.renderer !== renderer || self.top != top else {
            return
        }
        self.renderer = renderer
        self.top = top
        elements = nil
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard let renderer, let context = UIGraphicsGetCurrentContext() else {
            return
        }
        context.translateBy(x: 0, y: -top)
        renderer.draw(from: top + rect.minY, to: top + rect.maxY, in: context, width: bounds.width)
    }

    /// A line of code an element, in the tile it starts in.
    override var accessibilityElements: [Any]? {
        get {
            if let elements {
                return elements
            }
            guard let renderer else {
                return nil
            }
            let made: [Any] = renderer.rows(from: top, to: top + bounds.height).compactMap { row in
                guard renderer.rows.tops[row] >= top, let spoken = renderer.spoken(row) else {
                    return nil
                }
                let element = UIAccessibilityElement(accessibilityContainer: self)
                element.accessibilityLabel = spoken.label
                element.accessibilityValue = spoken.value
                element.accessibilityTraits = spoken.isHeader ? .header : .staticText
                element.accessibilityFrameInContainerSpace = CGRect(
                    x: 0, y: renderer.rows.tops[row] - top, width: bounds.width, height: renderer.rows.tops[row + 1] - renderer.rows.tops[row]
                )
                return element
            }
            elements = made
            return made
        }
        set {}
    }
}

final class DiffCardView: UIView {
    private(set) var file: FileID?
    private(set) var renderer: DiffRenderer?
    let codeView = CodeView()
    private let header = UIView()
    private let headerFill = UIView()
    private let headerLine = UIView()
    private let border = UIView()
    private var headerContent: (any UIView & UIContentView)?
    private var bodyContent: (any UIView & UIContentView)?
    private var tiles: [Int: DiffTile] = [:]
    private var spareTiles: [DiffTile] = []
    /// Called when its header is tapped.
    var onHeaderTap: () -> Void = {}

    private static let tileHeight: CGFloat = 320

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        layer.cornerRadius = ReaderLayout.radius
        layer.cornerCurve = .continuous
        headerFill.layer.cornerRadius = ReaderLayout.radius
        headerFill.layer.cornerCurve = .continuous
        headerFill.layer.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]
        headerFill.layer.borderWidth = 1
        header.clipsToBounds = true
        border.layer.cornerRadius = ReaderLayout.radius
        border.layer.cornerCurve = .continuous
        border.layer.borderWidth = 1
        border.isUserInteractionEnabled = false
        header.addSubview(headerFill)
        header.addSubview(headerLine)
        header.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapHeader)))
        addSubview(codeView)
        addSubview(border)
        addSubview(header)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("Made in code")
    }

    @objc private func tapHeader() {
        onHeaderTap()
    }

    func show(_ file: FileID, style: DiffStyle) {
        if self.file != file {
            self.file = file
            codeView.clearSelection()
        }
        backgroundColor = UIColor(cgColor: style.cg(style.theme.card))
        header.backgroundColor = UIColor(cgColor: style.cg(style.theme.backdrop))
        headerFill.backgroundColor = backgroundColor
        let line = style.cg(style.theme.line)
        headerFill.layer.borderColor = line
        border.layer.borderColor = line
        headerLine.backgroundColor = UIColor(cgColor: line)
        codeView.tintColor = UIColor(cgColor: style.cg(style.theme.accent))
    }

    func setHeader(_ view: some View) {
        headerContent = Self.host(view, in: headerContent, over: header)
    }

    func setBody(_ body: CardBody) {
        switch body {
        case .code(let renderer):
            bodyContent?.removeFromSuperview()
            bodyContent = nil
            codeView.isHidden = false
            if self.renderer !== renderer {
                self.renderer = renderer
                codeView.show(renderer)
            }
        case .view(let view):
            renderer = nil
            codeView.show(nil)
            codeView.isHidden = true
            dropTiles { _ in true }
            let content = Self.host(view, in: bodyContent, over: self)
            if bodyContent == nil {
                insertSubview(content, belowSubview: border)
            }
            bodyContent = content
        }
    }

    private static func host(_ view: some View, in old: (any UIView & UIContentView)?, over parent: UIView) -> any UIView & UIContentView {
        // A card runs past the screen's safe area as it scrolls, which would
        // move what's in it.
        let configuration = UIHostingConfiguration {
            view
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .top)
                .ignoresSafeArea()
        }
        .margins(.all, 0)
        .minSize(width: 0, height: 0)
        if let old {
            old.configuration = configuration
            return old
        }
        let content = configuration.makeContentView()
        content.backgroundColor = .clear
        parent.addSubview(content)
        return content
    }

    /// Lays the card out with its rows between two heights drawn.
    func layOut(headerTop: CGFloat, headerHeight: CGFloat, bodyHeight: CGFloat, visible: ClosedRange<CGFloat>) {
        let width = bounds.width
        header.frame = CGRect(x: 0, y: headerTop, width: width, height: headerHeight)
        // Its bottom border is past its end.
        headerFill.frame = CGRect(x: 0, y: 0, width: width, height: headerHeight + 2)
        headerLine.frame = CGRect(x: 0, y: headerHeight - 1, width: width, height: 1)
        headerContent?.frame = CGRect(x: 0, y: 0, width: width, height: headerHeight - 1)
        border.frame = bounds
        let body = CGRect(x: 0, y: headerHeight, width: width, height: bodyHeight)
        bodyContent?.frame = body
        codeView.frame = body
        guard let renderer else {
            return
        }
        let height = Self.tileHeight
        let first = max(0, Int(visible.lowerBound / height))
        let last = min(Int(visible.upperBound / height), Int((bodyHeight - 1) / height))
        let wanted = first <= last ? first...last : nil
        dropTiles { wanted?.contains($0) != true }
        for index in wanted.map(Array.init) ?? [] {
            let tile = tiles[index] ?? spareTiles.popLast() ?? DiffTile()
            tile.frame = CGRect(x: 0, y: CGFloat(index) * height, width: width, height: min(height, bodyHeight - CGFloat(index) * height))
            tile.show(renderer, top: CGFloat(index) * height)
            if tiles[index] == nil {
                tiles[index] = tile
                codeView.insertSubview(tile, at: 0)
            }
        }
        codeView.accessibilityElements = tiles.sorted { $0.key < $1.key }.map(\.value)
    }

    private func dropTiles(where isDropped: (Int) -> Bool) {
        for (index, tile) in tiles where isDropped(index) {
            tile.removeFromSuperview()
            tiles[index] = nil
            if spareTiles.count < 4 {
                spareTiles.append(tile)
            }
        }
    }

    func prepareForReuse() {
        file = nil
        renderer = nil
        codeView.show(nil)
        dropTiles { _ in true }
        spareTiles = []
    }
}

extension DiffRenderer {
    /// How a row is read aloud.
    func spoken(_ row: Int) -> (label: String, value: String?, isHeader: Bool)? {
        switch rows.rows[row] {
        case .hunk(let hunk):
            return (rows.content.hunks[hunk].header, nil, true)
        case .noNewline:
            return ("No newline at end of file", nil, false)
        case .hiddenCharacters:
            return ("Contains hidden bidirectional Unicode characters that may alter text order.", nil, false)
        case .omitted(let count):
            return ("\(count) more lines on your Mac", nil, false)
        case .line:
            guard let line = rows.line(row) else {
                return nil
            }
            let kind: String? = switch line.kind {
            case .context: nil
            case .added: "added"
            case .deleted: "deleted"
            }
            let number = (line.newNumber ?? line.oldNumber).map { "line \($0)" }
            return (line.text.isEmpty ? "Empty line" : line.text, [kind, number].compactMap(\.self).joined(separator: ", "), false)
        }
    }
}
#endif
