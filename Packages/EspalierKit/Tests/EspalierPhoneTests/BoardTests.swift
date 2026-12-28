// A board sorted into Home's sections, work sorted into folders, links to
// work, and what a push carries.

import EspalierLink
import EspalierPhoneData
import Foundation
import TestSupport
import Testing

@testable import EspalierPhone

@Suite struct BoardTests {
    private func board(_ states: [WorkState]) -> Board {
        Board(
            asOf: Date(timeIntervalSince1970: 0),
            work: states.enumerated().map { WorkCard(id: WorkID(rawValue: "\($0)"), title: "\($0)", head: nil, state: $1) },
            quietRepositoryCount: 0
        )
    }

    private struct Sorting: Sendable {
        var states: [WorkState]
        var isAway = false
        /// The sections, and the work in each by its place on the board.
        var sections: [(BoardOverview.Section.Kind, [String])]
    }

    @Test(arguments: [
        NamedCase("what's changing leads", Sorting(
            states: [.commitsToPush(1), .changingNow, .waitingOnChecks(pullRequest: 4), .filesChanged, .changingNow],
            sections: [(.changing, ["1", "4"]), (.needsYou, ["0", "3"]), (.waiting, ["2"])]
        )),
        NamedCase("what needs the user leads once the Mac is away", Sorting(
            states: [.changingNow, .operationStopped(.rebase, conflictedFiles: 1)], isAway: true,
            sections: [(.needsYou, ["1"]), (.changing, ["0"])]
        )),
        NamedCase("sections with nothing are left out", Sorting(states: [.merged(pullRequest: 1, base: "main")], sections: [(.needsYou, ["0"])])),
        NamedCase("an empty board has none", Sorting(states: [], sections: [])),
    ])
    private func sections(_ example: NamedCase<Sorting>) {
        let overview = BoardOverview(board(example.value.states), isAway: example.value.isAway, unseenCount: 0)
        #expect(overview.sections.map(\.kind) == example.value.sections.map(\.0))
        #expect(overview.sections.map { $0.work.map(\.title) } == example.value.sections.map(\.1))
    }

    // MARK: Folders

    private func file(_ path: String) -> WorkFile {
        WorkFile(id: FileID(rawValue: path), path: path, status: .modified, additions: nil, deletions: nil, contentID: "")
    }

    @Test func aFoldersFilesAreTogetherWhereItsFirstWas() {
        let files = ["b/1", "a/1", "top", "b/2", "a/deep/1", "a/2"].map(file)
        #expect(FileGroup.ordered(files).map(\.path) == ["b/1", "b/2", "a/1", "a/2", "top", "a/deep/1"])
        let ends = FileGroup.rows(files).compactMap { row -> [Bool]? in
            if case .file(_, let isFirst, let isLast) = row { [isFirst, isLast] } else { nil }
        }
        #expect(ends == [[true, false], [false, true], [true, false], [false, true], [true, true], [true, true]])
    }

    /// Git has these as two folders, though Swift's strings are equal.
    @Test func foldersAreToldApartByTheirBytes() {
        let files = ["caf\u{E9}/1", "cafe\u{301}/2", "caf\u{E9}/3"].map(file)
        #expect(FileGroup.ordered(files).map(\.name) == ["1", "3", "2"])
    }

    // MARK: Links and pushes

    @Test(arguments: ["plain", "a b&c=d#e/?%20", "\u{6F6E}\u{6C50}\u{1F30A}", ""])
    func aLinkToWorkNamesIt(_ id: String) {
        #expect(WorkLink.work(in: WorkLink.url(for: WorkID(rawValue: id))) == WorkID(rawValue: id))
    }

    private func pair() throws -> (mac: Pairing, phone: Pairing) {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        var invitation = PairingInvitation(relay: try #require(URL(string: "https://relay.example")), macName: "Studio", now: now)
        let answer = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: now)
        return (try invitation.accept(answer.hello, now: now).pairing, answer.pairing)
    }

    @Test func aPushOpensWithItsPairingAlone() throws {
        let (mac, phone) = try pair()
        let content = AlertContent(title: "harbor", body: "Quiet", work: WorkID(rawValue: "harbor"))
        let sealed = try LinkCipher(mac, side: .mac).seal(content, as: .push).base64EncodedString()
        let payload: [AnyHashable: Any] = [PushReading.sealedKey: sealed]
        #expect(PushReading.alert(payload, pairing: phone) == content)
        #expect(PushReading.alert(payload, pairing: try pair().phone) == nil)
        #expect(PushReading.alert(payload, pairing: nil) == nil)
        #expect(PushReading.alert([PushReading.sealedKey: "not sealed"], pairing: phone) == nil)
        #expect(PushReading.alert([:], pairing: phone) == nil)
    }

    /// The widget has only what the app left in the app group.
    @Test func theLiveActivityOpensWithTheKeyInTheAppGroup() throws {
        let (mac, phone) = try pair()
        let folder = FileManager.default.temporaryDirectory.appending(component: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let shared = SharedStore(directory: folder)
        let content = ActivityContent(
            asOf: Date(timeIntervalSince1970: 1_800_000_000), macName: "Studio", changingCount: 1,
            rows: [.init(id: WorkID(rawValue: "harbor"), title: "harbor", head: WorkHead(name: "main", tone: .blue), changes: nil)]
        )
        let cipher = LinkCipher(mac, side: .mac)
        let sealed = try cipher.seal(content, as: .push).base64EncodedString()
        #expect(PushReading.activity(sealed, opener: shared.pushOpener()) == nil)
        shared.setPushOpener(PushOpener(phone))
        #expect(PushReading.activity(sealed, opener: shared.pushOpener()) == content)
        // Another pairing's, and what isn't a push.
        #expect(PushReading.activity(sealed, opener: PushOpener(try pair().phone)) == nil)
        #expect(PushReading.activity(try cipher.seal(content, as: .live).base64EncodedString(), opener: shared.pushOpener()) == nil)
        shared.setPushOpener(nil)
        #expect(shared.pushOpener() == nil)
    }
}
