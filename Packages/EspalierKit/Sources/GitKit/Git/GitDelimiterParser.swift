// Ported from desktop/app/src/lib/git/git-delimiter-parser.ts

import EspalierSupport
import Foundation

/// One parsed record: a value for every field the parser was created with,
/// keyed on the caller's own key type (usually an enum).
public struct DelimitedRecord<Key: Hashable & Sendable, Value: Sendable>: Sendable {
    private let keys: [Key]
    private let values: [Value]

    init(keys: [Key], values: [Value]) {
        self.keys = keys
        self.values = values
    }

    /// The value of `key`. Every key the parser was created with has one.
    public subscript(_ key: Key) -> Value {
        for index in keys.indices where keys[index] == key {
            return values[index]
        }
        preconditionFailure("\(key) is not one of the parser's fields")
    }
}

/// The arguments to append to a `git log`-like call and the function that
/// parses its output. Returned by `createLogParser`.
public struct LogParser<Key: Hashable & Sendable>: Sendable {
    /// The arguments that need to be appended to the git call.
    public let formatArgs: [String]
    private let keys: [Key]

    init(keys: [Key], formatArgs: [String]) {
        self.keys = keys
        self.formatArgs = formatArgs
    }

    /// Parses the output of git, decoded as text.
    public func parse(_ value: String) -> [DelimitedRecord<Key, String>] {
        parseRecords(JSCompat.split(value, "\0"))
    }

    /// Parses the raw output of git.
    public func parse(_ value: Data) -> [DelimitedRecord<Key, Data>] {
        parseRecords(splitBuffer(value, "\0"))
    }

    /// The number of fields in a record (for output that interleaves other
    /// fields with the records, such as `--raw`).
    var fieldCount: Int {
        keys.count
    }

    /// A record of `fields`, one value per field in the parser's order (see
    /// `fieldCount`).
    func record<V: Sendable>(_ fields: ArraySlice<V>) -> DelimitedRecord<Key, V> {
        precondition(fields.count == keys.count, "a record needs \(keys.count) fields")
        return DelimitedRecord(keys: keys, values: Array(fields))
    }

    private func parseRecords<V: Sendable>(_ records: [V]) -> [DelimitedRecord<Key, V>] {
        let keyCount = keys.count
        guard keyCount > 0, records.count > keyCount else {
            return []
        }
        var entries: [DelimitedRecord<Key, V>] = []
        entries.reserveCapacity((records.count - 1) / keyCount)

        var i = 0
        while i < records.count - keyCount {
            entries.append(DelimitedRecord(keys: keys, values: Array(records[i..<(i + keyCount)])))
            i += keyCount
        }

        return entries
    }
}

/// Create a new parser suitable for parsing --format output from commands such
/// as `git log`, `git stash`, and other commands that are not derived from
/// `ref-filter`.
///
/// Returns an object with the arguments that need to be appended to the git
/// call and the parse function itself
///
/// - Parameter fields: An object keyed on the friendly name of the value being
///   parsed with the value being the format string of said value.
///
///   Example:
///
///   `let parser = createLogParser([Field.sha: "%H"])`
public func createLogParser<Key: Hashable & Sendable>(_ fields: KeyValuePairs<Key, String>) -> LogParser<Key> {
    let keys = fields.map(\.key)
    let format = fields.map(\.value).joined(separator: "%x00")
    let formatArgs = ["-z", "--format=\(format)"]

    return LogParser(keys: keys, formatArgs: formatArgs)
}

/// The arguments to append to a `git for-each-ref`-like call and the
/// function that parses its output. Returned by `createForEachRefParser`.
public struct ForEachRefParser<Key: Hashable & Sendable>: Sendable {
    /// The arguments that need to be appended to the git call.
    public let formatArgs: [String]
    private let keys: [Key]

    init(keys: [Key], formatArgs: [String]) {
        self.keys = keys
        self.formatArgs = formatArgs
    }

    /// Parses the output of git.
    ///
    /// - Throws: `GitLibError` when a record isn't followed by a newline.
    public func parse(_ value: String) throws -> [DelimitedRecord<Key, String>] {
        let keyCount = keys.count
        guard keyCount > 0, !value.isEmpty else {
            return []
        }
        let utf8 = value.utf8
        // Locate every NUL boundary in one pass without splitting into an
        // intermediate `[String]` array first.
        var fieldStarts: [String.UTF8View.Index] = []
        var fieldEnds: [String.UTF8View.Index] = []
        let estimatedRecords = max(utf8.count / 100, 1)
        fieldStarts.reserveCapacity(estimatedRecords * (keyCount + 1))
        fieldEnds.reserveCapacity(estimatedRecords * (keyCount + 1))

        var cursor = utf8.startIndex
        while true {
            if let nul = utf8[cursor...].firstIndex(of: 0) {
                fieldStarts.append(cursor)
                fieldEnds.append(nul)
                cursor = utf8.index(after: nul)
            } else {
                fieldStarts.append(cursor)
                fieldEnds.append(utf8.endIndex)
                break
            }
        }

        let recordCount = fieldStarts.count
        let stride = keyCount + 1
        var entries: [DelimitedRecord<Key, String>] = []
        if recordCount > 1 {
            entries.reserveCapacity((recordCount - 1) / stride)
        }

        var current: [String] = []
        current.reserveCapacity(keyCount)

        // start at 1 to avoid 0 modulo X problem. The first record is guaranteed
        // to be empty anyway (due to %00 at the start of --format)
        var i = 1
        while i < recordCount - 1 {
            let start = fieldStarts[i]
            let end = fieldEnds[i]
            if i % stride == 0 {
                let isNewline = utf8.distance(from: start, to: end) == 1 && utf8[start] == 0x0A
                if !isNewline {
                    throw GitLibError("Expected newline")
                }
                i += 1
                continue
            }

            current.append(String(value[start..<end]))
            i += 1

            if current.count == keyCount {
                entries.append(DelimitedRecord(keys: keys, values: current))
                current = []
                current.reserveCapacity(keyCount)
            }
        }

        return entries
    }
}

/// Create a new parser suitable for parsing --format output from commands such
/// as `git for-each-ref`, `git branch`, and other commands that are not derived
/// from `git log`.
///
/// Returns an object with the arguments that need to be appended to the git
/// call and the parse function itself
///
/// - Parameter fields: An object keyed on the friendly name of the value being
///   parsed with the value being the format string of said value.
///
///   Example:
///
///   `let parser = createForEachRefParser([Field.sha: "%(objectname)"])`
public func createForEachRefParser<Key: Hashable & Sendable>(
    _ fields: KeyValuePairs<Key, String>
) -> ForEachRefParser<Key> {
    let keys = fields.map(\.key)
    let format = fields.map(\.value).joined(separator: "%00")
    let formatArgs = ["--format=%00\(format)%00"]

    return ForEachRefParser(keys: keys, formatArgs: formatArgs)
}
