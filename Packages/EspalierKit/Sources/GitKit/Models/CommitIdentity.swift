// Ported from desktop/app/src/models/commit-identity.ts

import EspalierSupport
import Foundation

/// The largest magnitude, in milliseconds since the epoch, that a JavaScript
/// `Date` can represent. Beyond it, `new Date(ms)` is an invalid date.
private let maximumDateMilliseconds = 8.64e15

/// A tuple of name, email, and date for the author or commit
/// info in a commit.
public struct CommitIdentity: Hashable, Sendable, CustomStringConvertible {
    /// Parses a Git ident string (GIT_AUTHOR_IDENT or GIT_COMMITTER_IDENT)
    /// into a commit identity. Throws an error if identify string is invalid.
    public static func parseIdentity(_ identity: String) throws -> CommitIdentity {
        // See fmt_ident in ident.c:
        //  https://github.com/git/git/blob/3ef7618e6/ident.c#L346
        //
        // Format is "NAME <EMAIL> DATE"
        //  Markus Olsson <j.markus.olsson@gmail.com> 1475670580 +0200
        //
        // Matches `/^(.*?) <(.*?)> (\d+) (\+|-)?(\d{2})(\d{2})/` directly on
        // UTF-8 bytes without ICU regex overhead.
        guard let parsed = parseIdentityBytes(identity) else {
            throw ModelError("Couldn't parse identity \(identity)")
        }

        // The date is specified as seconds from the epoch. Like JavaScript's
        // `parseInt`, a long run of digits loses precision rather than
        // failing, and a date out of JavaScript's range is invalid.
        guard let secondsSinceEpoch = Double(parsed.seconds),
              (secondsSinceEpoch * 1000).magnitude <= maximumDateMilliseconds
        else {
            throw ModelError("Couldn't parse identity \(identity), invalid date")
        }
        let date = Date(timeIntervalSince1970: secondsSinceEpoch)

        return CommitIdentity(name: parsed.name, email: parsed.email, date: date)
    }

    private static func parseIdentityBytes(
        _ identity: String
    ) -> (name: String, email: String, seconds: Substring)? {
        let utf8 = identity.utf8
        // JS `.` stops at LF, CR, U+2028 (E2 80 A8), and U+2029 (E2 80 A9).
        var lineEnd = utf8.startIndex
        while lineEnd < utf8.endIndex {
            let b = utf8[lineEnd]
            if b == 0x0A || b == 0x0D {
                break
            }
            if b == 0xE2 {
                let n1 = utf8.index(after: lineEnd)
                if n1 < utf8.endIndex, utf8[n1] == 0x80 {
                    let n2 = utf8.index(after: n1)
                    if n2 < utf8.endIndex, utf8[n2] == 0xA8 || utf8[n2] == 0xA9 {
                        break
                    }
                }
            }
            utf8.formIndex(after: &lineEnd)
        }

        @inline(__always)
        func isDigit(_ b: UInt8) -> Bool {
            b >= UInt8(ascii: "0") && b <= UInt8(ascii: "9")
        }

        // Non-greedy `^(.*?) <(.*?)> (\d+) (\+|-)?(\d{2})(\d{2})`:
        // try the leftmost `" <"` first, then the leftmost `"> "` after it
        // whose suffix matches `\d+ [+-]?\d{4}`.
        var nameEnd = utf8.startIndex
        while nameEnd < lineEnd {
            if utf8[nameEnd] == UInt8(ascii: " ") {
                let lt = utf8.index(after: nameEnd)
                if lt < lineEnd, utf8[lt] == UInt8(ascii: "<") {
                    let emailStart = utf8.index(after: lt)
                    var emailEnd = emailStart
                    while emailEnd < lineEnd {
                        if utf8[emailEnd] == UInt8(ascii: ">") {
                            let sp = utf8.index(after: emailEnd)
                            if sp < lineEnd, utf8[sp] == UInt8(ascii: " ") {
                                let secStart = utf8.index(after: sp)
                                var secEnd = secStart
                                while secEnd < lineEnd, isDigit(utf8[secEnd]) {
                                    utf8.formIndex(after: &secEnd)
                                }
                                if secEnd > secStart, secEnd < lineEnd, utf8[secEnd] == UInt8(ascii: " ") {
                                    var tz = utf8.index(after: secEnd)
                                    if tz < lineEnd, utf8[tz] == UInt8(ascii: "+") || utf8[tz] == UInt8(ascii: "-") {
                                        utf8.formIndex(after: &tz)
                                    }
                                    var digits = 0
                                    while digits < 4, tz < lineEnd, isDigit(utf8[tz]) {
                                        digits += 1
                                        utf8.formIndex(after: &tz)
                                    }
                                    if digits == 4 {
                                        return (
                                            String(identity[utf8.startIndex..<nameEnd]),
                                            String(identity[emailStart..<emailEnd]),
                                            identity[secStart..<secEnd]
                                        )
                                    }
                                }
                            }
                        }
                        utf8.formIndex(after: &emailEnd)
                    }
                }
            }
            utf8.formIndex(after: &nameEnd)
        }
        return nil
    }

    public let name: String
    public let email: String
    public let date: Date

    public init(name: String, email: String, date: Date) {
        self.name = name
        self.email = email
        self.date = date
    }

    /// `name <email>`.
    public var description: String {
        "\(name) <\(email)>"
    }
}
