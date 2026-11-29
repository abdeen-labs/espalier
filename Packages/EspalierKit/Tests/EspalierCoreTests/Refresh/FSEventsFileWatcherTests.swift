// These watch real temporary directories with FSEvents. Waits end as soon
// as the expected event arrives, or when the test's hang guard cancels
// them.

@testable import EspalierCore
import EspalierSupport
import Foundation
import Synchronization
import Testing
import TestSupport

private let latency: Duration = .milliseconds(50)

/// A subscription's events, collected as they arrive, so a test can wait for
/// one without ending the stream. (SharedFileWatcherTests.swift uses it
/// too.)
final class EventCollector: Sendable {
    private struct State {
        var events: [FileWatchEvent] = []
        var isFinished = false
    }

    private let state = Mutex(State())
    /// Yields each time events arrive or the subscription finishes.
    private let changes: AsyncStream<Void>
    private let changed: AsyncStream<Void>.Continuation

    private init() {
        (changes, changed) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1))
    }

    /// Starts collecting `subscription`'s events.
    static func collecting(_ subscription: FileWatchSubscription) -> EventCollector {
        let collector = EventCollector()
        Task {
            for await batch in subscription.events {
                collector.state.withLock { $0.events += batch }
                collector.changed.yield()
            }
            collector.state.withLock { $0.isFinished = true }
            collector.changed.yield()
        }
        return collector
    }

    var events: [FileWatchEvent] {
        state.withLock { $0.events }
    }

    var isFinished: Bool {
        state.withLock { $0.isFinished }
    }

    /// Waits until `condition` holds for the events so far, checking again
    /// each time events arrive or the subscription finishes. Returns
    /// whether it held: false once the waiting task is cancelled first (as
    /// a test's hang guard does).
    func wait(until condition: (_ events: [FileWatchEvent], _ isFinished: Bool) -> Bool) async -> Bool {
        func holds() -> Bool {
            let (events, isFinished) = state.withLock { ($0.events, $0.isFinished) }
            return condition(events, isFinished)
        }
        if holds() {
            return true
        }
        // The stream ends only when this task is cancelled.
        for await _ in changes {
            if holds() {
                return true
            }
        }
        return false
    }

    /// Waits until an event for `path` arrives, and returns the first one.
    func firstEvent(for path: String) async -> FileWatchEvent? {
        _ = await wait { events, _ in events.contains { $0.path == path } }
        return events.first { $0.path == path }
    }
}

private func write(_ text: String, to path: String) throws {
    try Data(text.utf8).write(to: URL(filePath: path))
}

/// A source of FSEvents' own streams that records what each is asked for,
/// and refuses the first few.
private final class RecordingStreams: Sendable {
    private struct State {
        var requests: [FSEventsStreamSource.Request] = []
        var refusals: Int
    }

    private let state: Mutex<State>
    /// Yields each time a stream is asked for.
    private let changes: AsyncStream<Void>
    private let changed: AsyncStream<Void>.Continuation

    init(refusing refusals: Int = 0) {
        state = Mutex(State(refusals: refusals))
        (changes, changed) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1))
    }

    var source: FSEventsStreamSource {
        FSEventsStreamSource { [self] request, callback, context in
            let refuses = state.withLock { state -> Bool in
                state.requests.append(request)
                guard state.refusals > 0 else {
                    return false
                }
                state.refusals -= 1
                return true
            }
            changed.yield()
            return refuses ? nil : FSEventsStreamSource.system.create(request, callback, context)
        }
    }

    var requests: [FSEventsStreamSource.Request] {
        state.withLock { $0.requests }
    }

    /// Waits until `count` streams have been asked for. Returns whether
    /// they were: false once the waiting task is cancelled first.
    func wait(forRequests count: Int) async -> Bool {
        if requests.count >= count {
            return true
        }
        // The stream ends only when this task is cancelled.
        for await _ in changes {
            if requests.count >= count {
                return true
            }
        }
        return false
    }
}

/// A watch of `watcher`'s with no directories yet, and what it delivers.
private func startWatch(_ watcher: FSEventsFileWatcher) -> (watch: any FileWatch, collector: EventCollector) {
    let (events, continuation) = AsyncStream.makeStream(of: [FileWatchEvent].self, bufferingPolicy: .unbounded)
    let watch = watcher.watch(latency: latency) { continuation.yield($0) }
    let subscription = FileWatchSubscription(events: events, cancel: {
        watch.cancel()
        continuation.finish()
    })
    return (watch, EventCollector.collecting(subscription))
}

/// A path longer than FSEvents takes.
private let overlongPath = "/" + String(repeating: "a", count: 1100)

/// How many descriptors this process has open.
private func openDescriptorCount() -> Int {
    let size = proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, nil, 0)
    guard size > 0 else {
        return 0
    }
    let buffer = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<proc_fdinfo>.alignment)
    defer { buffer.deallocate() }
    return Int(proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, buffer, size)) / MemoryLayout<proc_fdinfo>.stride
}

@Suite("FSEventsFileWatcher", .hangGuard(minutes: 5))
struct FSEventsFileWatcherTests {
    @Test("reports a file written under a watched directory, at its real path")
    func reportsWrites() async throws {
        let directory = try createTempDirectory()
        let subscription = FSEventsFileWatcher().subscribe(to: [directory], latency: latency)
        defer { subscription.cancel() }
        let collector = EventCollector.collecting(subscription)

        let file = POSIXPath.join(directory, "greeting.txt")
        try write("hello\n", to: file)

        let event = try #require(await collector.firstEvent(for: file))
        #expect(event.flags.contains(.itemIsFile))
        #expect(!event.flags.isDisjoint(with: [.itemCreated, .itemModified]))
        #expect(!collector.isFinished)
    }

    @Test("reports real paths for a directory watched through a symbolic link")
    func reportsRealPaths() async throws {
        // TestSupport's temporary directories are real paths.
        let directory = try createTempDirectory()
        let linked = POSIXPath.join(try createTempDirectory(), "link")
        try FileManager.default.createSymbolicLink(atPath: linked, withDestinationPath: directory)
        let subscription = FSEventsFileWatcher().subscribe(to: [linked], latency: latency)
        defer { subscription.cancel() }
        let collector = EventCollector.collecting(subscription)

        let file = POSIXPath.join(directory, "greeting.txt")
        try write("hello\n", to: file)

        #expect(await collector.firstEvent(for: file) != nil)
        #expect(!collector.events.contains { $0.path.hasPrefix(linked + "/") })
    }

    @Test("delivers nothing after cancel, and finishes the stream")
    func cancel() async throws {
        let directory = try createTempDirectory()
        let subscription = FSEventsFileWatcher().subscribe(to: [directory], latency: latency)
        let collector = EventCollector.collecting(subscription)

        let before = POSIXPath.join(directory, "before.txt")
        try write("before\n", to: before)
        #expect(await collector.firstEvent(for: before) != nil)

        subscription.cancel()
        subscription.cancel()
        #expect(await collector.wait { _, isFinished in isFinished })

        // A subscription still watching sees a sentinel written after the
        // change: by then, FSEvents has delivered the change too.
        let live = FSEventsFileWatcher().subscribe(to: [directory], latency: latency)
        defer { live.cancel() }
        let barrier = EventCollector.collecting(live)
        let after = POSIXPath.join(directory, "after.txt")
        try write("after\n", to: after)
        let sentinel = POSIXPath.join(directory, "sentinel.txt")
        try write("sentinel\n", to: sentinel)
        #expect(await barrier.firstEvent(for: sentinel) != nil)
        #expect(barrier.events.contains { $0.path == after })

        #expect(!collector.events.contains { $0.path == after })
    }

    @Test("a subscription to no directories finishes at once")
    func noPaths() async {
        let subscription = FSEventsFileWatcher().subscribe(to: [], latency: latency)
        let collector = EventCollector.collecting(subscription)
        #expect(await collector.wait { _, isFinished in isFinished })
        #expect(collector.events.isEmpty)
        subscription.cancel()
    }

    @Test("reports a watched directory's removal as a changed root")
    func rootChanged() async throws {
        let directory = try createTempDirectory()
        let subscription = FSEventsFileWatcher().subscribe(to: [directory], latency: latency)
        defer { subscription.cancel() }
        let collector = EventCollector.collecting(subscription)

        try FileManager.default.removeItem(atPath: directory)

        #expect(await collector.wait { events, _ in events.contains { $0.flags.contains(.rootChanged) } })
        let event = try #require(collector.events.first { $0.flags.contains(.rootChanged) })
        #expect(event.path == directory)
        // A changed root is numbered 0, below any watermark.
        #expect(event.id == 0)
        #expect(WatchEventClassifier.scope(for: event, in: WatchedPaths(
            workingDirectory: directory,
            gitDirectory: POSIXPath.join(directory, ".git"),
            commonDirectory: POSIXPath.join(directory, ".git")
        )) == .full)
    }

    @Test("a watch reports a watched directory's move as a changed root")
    func watchReportsMovedRoot() async throws {
        let watcher = FSEventsFileWatcher()
        let parent = try createTempDirectory()
        let directory = POSIXPath.join(parent, "repository")
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: false)
        // FSEvents has numbered the directory's creation, so the watch
        // starts after it: a subscription has received a later change.
        let witness = watcher.subscribe(to: [parent], latency: latency)
        let later = POSIXPath.join(parent, "later.txt")
        try write("later\n", to: later)
        #expect(await EventCollector.collecting(witness).firstEvent(for: later) != nil)
        witness.cancel()

        let (watch, collector) = startWatch(watcher)
        defer { watch.cancel() }
        watch.add([directory], since: watcher.currentEventID())
        // The stream runs once a change inside the directory arrives.
        let marker = POSIXPath.join(directory, "marker.txt")
        try write("marker\n", to: marker)
        #expect(await collector.firstEvent(for: marker) != nil)

        try FileManager.default.moveItem(atPath: directory, toPath: POSIXPath.join(parent, "moved"))

        #expect(await collector.wait { events, _ in events.contains { $0.flags.contains(.rootChanged) } })
        let event = try #require(collector.events.first { $0.flags.contains(.rootChanged) })
        #expect(event.path == directory)
        #expect(event.id == 0)
    }

    @Test("a subscription watches its other directories when one's path is too long for FSEvents")
    func subscriptionLeavesOutOverlongPath() async throws {
        let directory = try createTempDirectory()
        let subscription = FSEventsFileWatcher().subscribe(to: [overlongPath, directory], latency: latency)
        defer { subscription.cancel() }
        let collector = EventCollector.collecting(subscription)

        let file = POSIXPath.join(directory, "greeting.txt")
        try write("hello\n", to: file)

        // A subscription whose stream couldn't be made finishes.
        #expect(await collector.wait { events, isFinished in isFinished || events.contains { $0.path == file } })
        #expect(collector.events.contains { $0.path == file })
    }

    @Test("a watch watches its other directories when one's path is too long for FSEvents")
    func watchLeavesOutOverlongPath() async throws {
        let streams = RecordingStreams()
        let watcher = FSEventsFileWatcher(streams: streams.source)
        let directory = try createTempDirectory()
        let (watch, collector) = startWatch(watcher)
        defer { watch.cancel() }

        watch.add([overlongPath, directory], since: watcher.currentEventID())
        #expect(await streams.wait(forRequests: 1))
        try #require(streams.requests.first?.paths == [directory])

        let file = POSIXPath.join(directory, "greeting.txt")
        try write("hello\n", to: file)
        #expect(await collector.firstEvent(for: file) != nil)
    }

    @Test("a watch whose stream can't be made tries once more when its directories next change, from the same event")
    func watchRetriesAtNextChange() async throws {
        let streams = RecordingStreams(refusing: 1)
        let watcher = FSEventsFileWatcher(streams: streams.source)
        let first = try createTempDirectory()
        let second = try createTempDirectory()
        let (watch, collector) = startWatch(watcher)
        defer { watch.cancel() }

        let start = watcher.currentEventID()
        watch.add([first], since: start)
        #expect(await streams.wait(forRequests: 1))
        // Nothing is watched: this change reaches no stream.
        let early = POSIXPath.join(first, "early.txt")
        try write("early\n", to: early)

        watch.add([second], since: watcher.currentEventID())
        #expect(await streams.wait(forRequests: 2))
        // No stream was asked for in between.
        var requests = streams.requests
        try #require(requests.count == 2)
        #expect(requests[0] == FSEventsStreamSource.Request(paths: [first], since: start, latency: latency))
        #expect(Set(requests[1].paths) == [first, second])
        #expect(requests[1].since == start)

        // The stream that was made starts where the refused one was to:
        // the change made meanwhile arrives, as do later ones.
        #expect(await collector.firstEvent(for: early) != nil)
        let late = POSIXPath.join(second, "late.txt")
        try write("late\n", to: late)
        #expect(await collector.firstEvent(for: late) != nil)
        requests = streams.requests
        #expect(requests.count == 2)
    }

    @Test("watching directories keeps no descriptors open")
    func watchingOpensNoDescriptors() async throws {
        let watcher = FSEventsFileWatcher()
        let parent = try createTempDirectory()
        let directories = (0..<300).map { POSIXPath.join(parent, "repository-\($0)") }
        for directory in directories {
            try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: false)
        }
        let (watch, collector) = startWatch(watcher)
        defer { watch.cancel() }

        let before = openDescriptorCount()
        watch.add(directories, since: watcher.currentEventID())
        // The stream runs once a change inside a directory arrives.
        let marker = POSIXPath.join(try #require(directories.last), "marker.txt")
        try write("marker\n", to: marker)
        #expect(await collector.firstEvent(for: marker) != nil)

        // A descriptor for each directory and for every one above it, which
        // FSEvents can keep, would be more than 3,000 here; the tests
        // running alongside open far fewer than 1,000.
        #expect(openDescriptorCount() - before < 1000)
    }
}

@Suite("WatchedRoots")
struct WatchedRootsTests {
    /// A watched directory, an event, and whether the event changes the
    /// directory itself.
    typealias Case = NamedCase<(root: String, event: FileWatchEvent, changesRoot: Bool)>

    static let cases: [Case] = [
        Case("the directory moved", ("/repos/app", FileWatchEvent(path: "/repos/app", flags: [.itemRenamed, .itemIsDir], id: 7), true)),
        Case("the directory removed", ("/repos/app", FileWatchEvent(path: "/repos/app", flags: [.itemRemoved, .itemIsDir], id: 7), true)),
        Case("the directory created", ("/repos/app", FileWatchEvent(path: "/repos/app", flags: [.itemCreated, .itemIsDir], id: 7), true)),
        Case("the directory given with a slash at its end", ("/repos/app/", FileWatchEvent(path: "/repos/app", flags: [.itemRemoved, .itemIsDir], id: 7), true)),
        Case(
            "the directory's name reported decomposed",
            ("/repos/caf\u{E9}", FileWatchEvent(path: "/repos/cafe\u{301}", flags: [.itemRenamed, .itemIsDir], id: 7), true)
        ),
        Case("the directory's own attributes changed", ("/repos/app", FileWatchEvent(path: "/repos/app", flags: [.itemInodeMetaMod, .itemIsDir], id: 7), false)),
        Case("a file inside it removed", ("/repos/app", FileWatchEvent(path: "/repos/app/file.txt", flags: [.itemRemoved, .itemIsFile], id: 7), false)),
        Case("a directory beside it whose name starts with its name moved", ("/repos/app", FileWatchEvent(path: "/repos/app2", flags: [.itemRenamed, .itemIsDir], id: 7), false)),
        Case("the directory above it moved", ("/repos/app", FileWatchEvent(path: "/repos", flags: [.itemRenamed, .itemIsDir], id: 7), false))
    ]

    @Test("puts a changed root before an event that moves, removes, or creates a watched directory itself", arguments: cases)
    func marksRootChanges(_ testCase: Case) {
        let (root, event, changesRoot) = testCase.value
        let other = FileWatchEvent(path: "/elsewhere/file.txt", flags: [.itemModified, .itemIsFile], id: 6)

        let marked = WatchedRoots([root, "/repos/other"]).markingRootChanges(in: [other, event])

        let changedRoot = FileWatchEvent(path: root, flags: .rootChanged, id: 0)
        #expect(marked == (changesRoot ? [other, changedRoot, event] : [other, event]))
    }
}
