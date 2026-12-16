// How commit messages show EspalierCore's `Tokenizer` tokens. Shortcodes
// become emoji wherever a commit's summary shows (commit rows, Undo Commit,
// and an operation's progress). A commit's header and Commit Info also
// link: URLs, and in GitHub repositories issue references (`#123`, and the
// repository's issue URLs shortened to them) and mentions (`@login`). Text
// the tokenizer leaves alone still gets links for other URLs and email
// addresses (`NSDataDetector`). GitHub's custom emoji (`:shipit:`) are
// images, so their shortcodes stay text.

import EspalierCore
import Foundation
import GitHubKit
import SwiftUI
import Synchronization

nonisolated enum RichText {
    /// `text` with its emoji shortcodes (`:tada:`) as emoji.
    static func emojified(_ text: String) -> String {
        // Most summaries (including conventional commits like `feat(ui): ...`)
        // have no `:shortcode:` pair at all.
        guard mayContainEmojiShortcode(text) else {
            return text
        }
        var result = ""
        for token in Tokenizer(emoji: EmojiTable.all).tokenize(text) {
            if case .emoji(_, let emoji?) = token {
                result += emoji
            } else {
                result += token.text
            }
        }
        return result
    }

    /// Fast scan for at least two `:` bytes enclosing non-empty shortcode
    /// characters (`[A-Za-z0-9_+-]`), avoiding `Tokenizer` on conventional
    /// commit prefixes (`feat(ui): ...`, `fix: ...`).
    private static func mayContainEmojiShortcode(_ text: String) -> Bool {
        var inCandidate = false
        var candidateLength = 0
        for byte in text.utf8 {
            if byte == UInt8(ascii: ":") {
                if inCandidate && candidateLength > 0 {
                    return true
                }
                inCandidate = true
                candidateLength = 0
            } else if inCandidate {
                let isShortcodeChar = (byte >= UInt8(ascii: "a") && byte <= UInt8(ascii: "z"))
                    || (byte >= UInt8(ascii: "A") && byte <= UInt8(ascii: "Z"))
                    || (byte >= UInt8(ascii: "0") && byte <= UInt8(ascii: "9"))
                    || byte == UInt8(ascii: "_") || byte == UInt8(ascii: "+") || byte == UInt8(ascii: "-")
                if isShortcodeChar {
                    candidateLength += 1
                } else {
                    inCandidate = false
                    candidateLength = 0
                }
            }
        }
        return false
    }

    /// `text` with emoji and links: URLs, and for a GitHub repository its
    /// issue references and mentions.
    ///
    /// - Parameters:
    ///   - gitHubRepository: The repository references link to (the one a
    ///     fork contributes to; `getNonForkGitHubRepository`); nil links
    ///     only URLs.
    ///   - underlinesLinks: The `underlineLinks` setting.
    static func attributed(_ text: String, gitHubRepository: GitHubRepository?, underlinesLinks: Bool) -> AttributedString {
        var result = AttributedString()
        for token in Tokenizer(emoji: EmojiTable.all, gitHubRepository: gitHubRepository).tokenize(text) {
            switch token {
            case .text(let text):
                result += detectingLinks(text, underlinesLinks: underlinesLinks)
            case .emoji(let shortcode, let emoji):
                result += AttributedString(emoji ?? shortcode)
            case .link(let text, let url):
                var link = AttributedString(text)
                if let url = URL(string: url) {
                    link.link = url
                    if underlinesLinks {
                        link.underlineStyle = .single
                    }
                }
                result += link
            }
        }
        return result
    }

    /// Shared link detector, compiled once instead of per commit message.
    private static let linkDetector = Mutex<NSDataDetector?>(
        try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)
    )

    /// `text` with the links `NSDataDetector` finds in it.
    private static func detectingLinks(_ text: String, underlinesLinks: Bool) -> AttributedString {
        var attributed = AttributedString(text)
        // Quick skip when there's no `.` or `:` or `@` (a URL or email requires one).
        guard text.utf8.contains(where: { $0 == UInt8(ascii: ".") || $0 == UInt8(ascii: ":") || $0 == UInt8(ascii: "@") }) else {
            return attributed
        }
        let range = NSRange(text.startIndex..., in: text)
        let matches: [(NSRange, URL)] = linkDetector.withLock { detector in
            guard let detector else { return [] }
            return detector.matches(in: text, range: range).compactMap { match in
                guard let url = match.url else { return nil }
                return (match.range, url)
            }
        }
        for (matchRange, url) in matches {
            guard let textRange = Range(matchRange, in: text),
                  let lower = AttributedString.Index(textRange.lowerBound, within: attributed),
                  let upper = AttributedString.Index(textRange.upperBound, within: attributed) else {
                continue
            }
            attributed[lower..<upper].link = url
            if underlinesLinks {
                attributed[lower..<upper].underlineStyle = .single
            }
        }
        return attributed
    }
}
