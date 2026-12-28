// A card's code as text that can be selected and copied, with the system's
// own selection. The tiles over it draw the code; this answers where its
// characters are.

#if os(iOS)
import UIKit

/// A place in a file's code: an offset in its `DiffText`.
private final class CodePosition: UITextPosition {
    let offset: Int

    init(_ offset: Int) {
        self.offset = offset
    }
}

private final class CodeRange: UITextRange {
    let range: Range<Int>

    init(_ range: Range<Int>) {
        self.range = range
    }

    override var start: UITextPosition { CodePosition(range.lowerBound) }
    override var end: UITextPosition { CodePosition(range.upperBound) }
    override var isEmpty: Bool { range.isEmpty }
}

private final class CodeSelectionRect: UITextSelectionRect {
    private let area: CGRect
    private let isStart: Bool
    private let isEnd: Bool

    init(_ area: CGRect, isStart: Bool, isEnd: Bool) {
        self.area = area
        self.isStart = isStart
        self.isEnd = isEnd
    }

    override var rect: CGRect { area }
    override var writingDirection: NSWritingDirection { .leftToRight }
    override var containsStart: Bool { isStart }
    override var containsEnd: Bool { isEnd }
    override var isVertical: Bool { false }
}

final class CodeView: UIView, UITextInput {
    private var renderer: DiffRenderer?
    /// Made when text is first touched.
    private var madeText: DiffText?
    private var selection: Range<Int>?
    private let noKeyboard = UIView(frame: .zero)

    weak var inputDelegate: (any UITextInputDelegate)?
    lazy var tokenizer: any UITextInputTokenizer = UITextInputStringTokenizer(textInput: self)
    var markedTextStyle: [NSAttributedString.Key: Any]?
    let markedTextRange: UITextRange? = nil

    override init(frame: CGRect) {
        super.init(frame: frame)
        let interaction = UITextInteraction(for: .nonEditable)
        interaction.textInput = self
        addInteraction(interaction)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("Made in code")
    }

    func show(_ renderer: DiffRenderer?) {
        guard self.renderer !== renderer else {
            return
        }
        clearSelection()
        self.renderer = renderer
        madeText = nil
    }

    func clearSelection() {
        if selection != nil {
            inputDelegate?.selectionWillChange(self)
            selection = nil
            inputDelegate?.selectionDidChange(self)
        }
        if isFirstResponder {
            _ = resignFirstResponder()
        }
    }

    private var text: DiffText? {
        if madeText == nil, let renderer {
            madeText = DiffText(renderer.rows)
        }
        return madeText
    }

    // MARK: The responder

    override var canBecomeFirstResponder: Bool { renderer != nil }
    /// Nothing's typed here.
    override var inputView: UIView? { noKeyboard }
    var isEditable: Bool { false }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned, selection != nil {
            inputDelegate?.selectionWillChange(self)
            selection = nil
            inputDelegate?.selectionDidChange(self)
        }
        return resigned
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        switch action {
        case #selector(copy(_:)): selection?.isEmpty == false
        case #selector(selectAll(_:)): (selection?.count ?? 0) < (text?.length ?? 0)
        default: false
        }
    }

    override func copy(_ sender: Any?) {
        if let selection, let text {
            UIPasteboard.general.string = text.source(selection)
        }
    }

    override func selectAll(_ sender: Any?) {
        selectedTextRange = CodeRange(0..<(text?.length ?? 0))
    }

    // MARK: Text

    func text(in range: UITextRange) -> String? {
        (range as? CodeRange).map { text?.drawn($0.range) ?? "" }
    }

    var selectedTextRange: UITextRange? {
        get { selection.map(CodeRange.init) }
        set {
            inputDelegate?.selectionWillChange(self)
            selection = (newValue as? CodeRange)?.range
            inputDelegate?.selectionDidChange(self)
        }
    }

    var beginningOfDocument: UITextPosition { CodePosition(0) }
    var endOfDocument: UITextPosition { CodePosition(text?.length ?? 0) }

    func textRange(from start: UITextPosition, to end: UITextPosition) -> UITextRange? {
        guard let start = start as? CodePosition, let end = end as? CodePosition else {
            return nil
        }
        return CodeRange(min(start.offset, end.offset)..<max(start.offset, end.offset))
    }

    func position(from position: UITextPosition, offset: Int) -> UITextPosition? {
        guard let position = position as? CodePosition else {
            return nil
        }
        let new = position.offset + offset
        return new >= 0 && new <= text?.length ?? 0 ? CodePosition(new) : nil
    }

    func position(from position: UITextPosition, in direction: UITextLayoutDirection, offset: Int) -> UITextPosition? {
        switch direction {
        case .left: return self.position(from: position, offset: -offset)
        case .up, .down:
            guard let renderer else {
                return nil
            }
            let caret = caretRect(for: position)
            let distance = CGFloat(offset) * renderer.rows.metrics.lineHeight * (direction == .up ? -1 : 1)
            return closestPosition(to: CGPoint(x: caret.midX, y: caret.midY + distance))
        default: return self.position(from: position, offset: offset)
        }
    }

    func compare(_ position: UITextPosition, to other: UITextPosition) -> ComparisonResult {
        let offsets = ((position as? CodePosition)?.offset ?? 0, (other as? CodePosition)?.offset ?? 0)
        return offsets.0 < offsets.1 ? .orderedAscending : offsets.0 > offsets.1 ? .orderedDescending : .orderedSame
    }

    func offset(from: UITextPosition, to: UITextPosition) -> Int {
        ((to as? CodePosition)?.offset ?? 0) - ((from as? CodePosition)?.offset ?? 0)
    }

    func position(within range: UITextRange, farthestIn direction: UITextLayoutDirection) -> UITextPosition? {
        direction == .left || direction == .up ? range.start : range.end
    }

    func characterRange(byExtending position: UITextPosition, in direction: UITextLayoutDirection) -> UITextRange? {
        self.position(from: position, in: direction, offset: 1).flatMap { textRange(from: position, to: $0) }
    }

    func baseWritingDirection(for position: UITextPosition, in direction: UITextStorageDirection) -> NSWritingDirection {
        .leftToRight
    }

    func setBaseWritingDirection(_ writingDirection: NSWritingDirection, for range: UITextRange) {}

    // MARK: Places on screen

    func caretRect(for position: UITextPosition) -> CGRect {
        guard let renderer, let position = position as? CodePosition, let place = text?.place(position.offset) else {
            return .zero
        }
        return renderer.caret(place.offset, row: place.row).offsetBy(dx: 0, dy: renderer.rows.tops[place.row])
    }

    func firstRect(for range: UITextRange) -> CGRect {
        selectionRects(for: range).first?.rect ?? .zero
    }

    /// The first line from where it starts, the last up to where it ends,
    /// and all between them.
    func selectionRects(for range: UITextRange) -> [UITextSelectionRect] {
        guard let renderer, let range = range as? CodeRange, !range.isEmpty else {
            return []
        }
        let start = caretRect(for: range.start)
        let end = caretRect(for: range.end)
        let left = renderer.columns.code
        let right = bounds.width - DiffColumns.trailing
        if start.minY == end.minY {
            return [CodeSelectionRect(CGRect(x: start.midX, y: start.minY, width: end.midX - start.midX, height: start.height), isStart: true, isEnd: true)]
        }
        var rects = [CodeSelectionRect(CGRect(x: start.midX, y: start.minY, width: max(2, right - start.midX), height: start.height), isStart: true, isEnd: false)]
        if end.minY > start.maxY {
            rects.append(CodeSelectionRect(CGRect(x: left, y: start.maxY, width: right - left, height: end.minY - start.maxY), isStart: false, isEnd: false))
        }
        rects.append(CodeSelectionRect(CGRect(x: left, y: end.minY, width: max(2, end.midX - left), height: end.height), isStart: false, isEnd: true))
        return rects
    }

    func closestPosition(to point: CGPoint) -> UITextPosition? {
        guard let renderer, let text, let row = renderer.rows.row(at: point.y).flatMap(renderer.rows.lineRow(near:)) else {
            return nil
        }
        let offset = renderer.offset(at: CGPoint(x: point.x, y: point.y - renderer.rows.tops[row]), row: row)
        return CodePosition(text.offset(row: row, offset))
    }

    func closestPosition(to point: CGPoint, within range: UITextRange) -> UITextPosition? {
        guard let position = closestPosition(to: point) as? CodePosition, let range = range as? CodeRange else {
            return nil
        }
        return CodePosition(min(max(position.offset, range.range.lowerBound), range.range.upperBound))
    }

    func characterRange(at point: CGPoint) -> UITextRange? {
        guard let position = closestPosition(to: point) as? CodePosition, position.offset < text?.length ?? 0 else {
            return nil
        }
        return CodeRange(position.offset..<position.offset + 1)
    }

    // MARK: Typing, which there's none of

    var hasText: Bool { (text?.length ?? 0) > 0 }
    func insertText(_ text: String) {}
    func deleteBackward() {}
    func replace(_ range: UITextRange, withText text: String) {}
    func setMarkedText(_ markedText: String?, selectedRange: NSRange) {}
    func unmarkText() {}
}
#endif
