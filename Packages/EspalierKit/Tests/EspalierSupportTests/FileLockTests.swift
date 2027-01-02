import EspalierSupport
import Foundation
import Testing
import TestSupport

@Suite("File lock")
struct FileLockTests {
    private func file() throws -> URL {
        URL(filePath: try createTempDirectory()).appending(path: "lock")
    }

    @Test("one holder at a time, until it lets go or is gone")
    func exclusive() throws {
        let file = try file()
        let second = FileLock(file)
        do {
            let first = FileLock(file)
            #expect(first.tryAcquire())
            #expect(first.tryAcquire())
            #expect(!second.tryAcquire())
            first.release()
            #expect(second.tryAcquire())
            #expect(!first.tryAcquire())
            second.release()
            #expect(first.tryAcquire())
        }
        #expect(second.tryAcquire())
    }

    @Test("waits for the holder to let go, and stops waiting when it's no longer wanted", .hangGuard(minutes: 5))
    func waits() async throws {
        let file = try file()
        let first = FileLock(file)
        let second = FileLock(file)
        #expect(first.tryAcquire())
        let scheduler = ImmediateScheduler()
        var looks = 0
        #expect(await !second.acquire(scheduler: scheduler) {
            looks += 1
            return looks < 3
        })
        #expect(await second.acquire(scheduler: scheduler) {
            first.release()
            return true
        })
        #expect(!first.tryAcquire())
    }
}
