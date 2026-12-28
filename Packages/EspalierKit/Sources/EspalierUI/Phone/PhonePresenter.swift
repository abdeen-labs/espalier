// What a paired iPhone shows as the Mac does: a branch's color on Home, what
// tells two repositories apart, and a diff's lines as the diff view draws
// them, with the changed parts of paired lines and syntax color.

import EspalierCore
import EspalierLink
import GitKit

/// The app's `PhonePresentation`.
nonisolated struct PhonePresenter: PhonePresentation {
    private let highlighter: any SyntaxHighlighter

    init(highlighter: any SyntaxHighlighter = TreeSitterHighlighter()) {
        self.highlighter = highlighter
    }

    @MainActor
    func tone(ofBranch name: String) -> BranchTone {
        let palette = TrackPalette.palette()
        guard !palette.isEmpty else {
            return .blue
        }
        return BranchTone(palette[BranchColors.index(of: name, count: palette.count)])
    }

    @MainActor
    func owner(of record: RepositoryRecord) -> String {
        RepositoryRowContent.disambiguation(for: record)
    }

    @concurrent
    func hunks(of diff: PhoneDiffText, lineLimit: Int) async -> (hunks: [LinkHunk], omittedLineCount: Int) {
        // Made of every line, so the last ones sent are paired as they are
        // on the Mac.
        let document = DiffDocument(input: DiffDocumentInput(hunks: diff.hunks, maxLineNumber: diff.maxLineNumber, isSplit: false))
        var tokens = FileTokens.none
        if let contents = diff.contents {
            tokens = await highlightContents(
                contents,
                path: diff.path,
                oldPath: diff.oldPath,
                hunks: Self.first(lineLimit, of: diff.hunks),
                tabSize: document.tabSize,
                highlighter: highlighter
            )
        }
        return limitedHunks(diff.hunks, lineLimit: lineLimit) { index, line in
            LinkLine(
                line,
                changed: Self.changedRange(of: index, in: document).map { [$0] } ?? [],
                tokens: (tokens.tokens(for: document.lines[index]) ?? []).compactMap(LinkToken.init)
            )
        }
    }

    /// The hunks up to their first `limit` lines, to color no more.
    private static func first(_ limit: Int, of hunks: [DiffHunk]) -> [DiffHunk] {
        var room = limit
        var result: [DiffHunk] = []
        for hunk in hunks {
            guard room > 0 else {
                break
            }
            // Its header is one of its lines, and isn't one sent.
            if hunk.lines.count <= room {
                result.append(hunk)
            } else {
                result.append(DiffHunk(
                    header: hunk.header,
                    lines: Array(hunk.lines.prefix(room + 1)),
                    unifiedDiffStart: hunk.unifiedDiffStart,
                    unifiedDiffEnd: hunk.unifiedDiffEnd,
                    expansionType: hunk.expansionType
                ))
            }
            room -= hunk.lines.count - 1
        }
        return result
    }

    /// The part of a deleted or added line that's not in its partner.
    private static func changedRange(of line: Int, in document: DiffDocument) -> LinkRange? {
        let partner = document.lines[line].partner
        guard partner >= 0 else {
            return nil
        }
        let isDeleted = document.lines[line].type == .delete
        let (deleted, added) = isDeleted ? (line, partner) : (partner, line)
        guard let change = intraLineChange(deleted: document.lines[deleted], added: document.lines[added]) else {
            return nil
        }
        let range = isDeleted ? change.before : change.after
        return range.length > 0 ? LinkRange(location: range.location, length: range.length) : nil
    }
}

extension BranchTone {
    nonisolated init(_ tone: TrackPalette.Tone) {
        self = switch tone {
        case .pink: .pink
        case .violet: .violet
        case .orange: .orange
        case .green: .green
        case .blue: .blue
        case .cyan: .cyan
        }
    }
}

extension LinkToken {
    /// Nil for plain text, which has no color of its own.
    nonisolated init?(_ token: SyntaxToken) {
        let kind: LinkTokenKind
        switch token.style {
        case .keyword: kind = .keyword
        case .string: kind = .string
        case .comment: kind = .comment
        case .number: kind = .number
        case .type: kind = .type
        case .function: kind = .function
        case .operatorOrPunctuation: kind = .punctuation
        case .plain: return nil
        }
        self.init(range: LinkRange(location: token.range.lowerBound, length: token.range.count), kind: kind)
    }
}
