// What an iPhone is sent of a diff: which characters changed and what color
// they have, as UTF-16 offsets into the line without its marker, and the
// pairing code, read back as a camera would.

import AppKit
import CoreImage
@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import SwiftUI
import Testing
import TestSupport
@testable import EspalierUI

@Suite("iPhone presentation", .offline) @MainActor
struct PhonePresenterTests {
    /// The lines an iPhone gets of a change from `old` to `new`.
    private func lines(_ path: String, from old: String, to new: String) async throws -> [LinkLine] {
        let repository = try setupEmptyRepository()
        let file = URL(filePath: POSIXPath.join(repository.path, path))
        try Data(old.utf8).write(to: file)
        try await runGit(["add", "-A"], repository)
        try await runGit(["commit", "-q", "-m", "Old"], repository)
        try Data(new.utf8).write(to: file)
        try await runGit(["commit", "-q", "-am", "New"], repository)
        let sha = try await runGit(["rev-parse", "HEAD"], repository).trimmingCharacters(in: .whitespacesAndNewlines)
        let change = try #require(try await loadCommitFiles(repository, sha).first)
        let diff = try await loadPhoneDiff(repository, change.change, .commit(sha: sha), presentation: PhonePresenter())
        guard case .text(let text) = diff.content else {
            throw TestSupportError("Not a text diff: \(diff.content)")
        }
        return text.hunks.flatMap(\.lines)
    }

    private func text(_ range: LinkRange, of line: LinkLine) -> String {
        (line.text as NSString).substring(with: NSRange(location: range.location, length: range.length))
    }

    @Test("the changed part of a line is the characters that changed, past ones that take two units and with Windows line ends", arguments: ["\n", "\r\n"])
    func changedParts(lineEnd: String) async throws {
        let lines = try await lines(
            "a.txt",
            from: "same" + lineEnd + "\u{1F333} caf\u{E9} old tail" + lineEnd,
            to: "same" + lineEnd + "\u{1F333} caf\u{E9} brand new tail" + lineEnd
        )
        #expect(lines.map(\.kind) == [.context, .deleted, .added])
        #expect(lines.map(\.oldNumber) == [1, 2, nil])
        #expect(lines.map(\.newNumber) == [1, nil, 2])
        #expect(lines.allSatisfy { !$0.text.contains("\r") })
        #expect(lines[1].changed.map { text($0, of: lines[1]) } == ["old"])
        #expect(lines[2].changed.map { text($0, of: lines[2]) } == ["brand new"])
    }

    @Test("a line's tokens are its own characters'")
    func tokens() async throws {
        let lines = try await lines(
            "a.swift",
            from: "let tree = \"\u{1F333}\" // one\n",
            to: "let tree = \"\u{1F333}\u{1F333}\" // two\n"
        )
        let added = try #require(lines.last)
        #expect(added.kind == .added)
        func tokens(_ kind: LinkTokenKind) -> [String] {
            added.tokens.filter { $0.kind == kind }.map { text($0.range, of: added) }
        }
        #expect(tokens(.keyword) == ["let"])
        #expect(tokens(.string).joined() == "\"\u{1F333}\u{1F333}\"")
        #expect(tokens(.comment) == ["// two"])
    }

    @Test("a camera reads the pairing code as it's drawn")
    func code() throws {
        let relay = try #require(URL(string: "https://espalier-relay-production.up.railway.app"))
        let url = PairingInvitation(relay: relay, macName: "A MacBook Pro with a Long Name", now: Date()).code.url
        let renderer = ImageRenderer(content: PairingCodeView(url: url))
        renderer.scale = 2
        let image = CIImage(cgImage: try #require(renderer.cgImage))
        let detector = try #require(CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]))
        let read = detector.features(in: image).compactMap { ($0 as? CIQRCodeFeature)?.messageString }
        #expect(read == [url.absoluteString])
    }
}
