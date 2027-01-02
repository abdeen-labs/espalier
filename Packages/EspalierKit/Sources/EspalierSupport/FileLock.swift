import Darwin
import Foundation
import Synchronization

/// A lock on a file that one process holds at a time. macOS lets it go when
/// the process that holds it ends, however that ends.
public final class FileLock: Sendable {
    private let url: URL
    private let descriptor = Mutex<Int32?>(nil)

    /// How often `acquire` looks again.
    public static let interval: Duration = .milliseconds(50)

    public init(_ url: URL) {
        self.url = url
    }

    deinit {
        release()
    }

    /// Takes the lock if nobody else holds it. Returns whether it's held
    /// here now.
    public func tryAcquire() -> Bool {
        descriptor.withLock { descriptor in
            if descriptor != nil {
                return true
            }
            let opened = open(url.path(percentEncoded: false), O_RDWR | O_CREAT | O_CLOEXEC, 0o600)
            guard opened >= 0 else {
                return false
            }
            guard flock(opened, LOCK_EX | LOCK_NB) == 0 else {
                close(opened)
                return false
            }
            descriptor = opened
            return true
        }
    }

    /// Waits for the lock while `isWanted` says so. Returns whether it's
    /// held here now.
    public nonisolated(nonsending) func acquire(scheduler: any Scheduler = SystemScheduler(), while isWanted: () -> Bool) async -> Bool {
        while !tryAcquire() {
            guard isWanted(), (try? await scheduler.sleep(for: Self.interval)) != nil else {
                return false
            }
        }
        return true
    }

    public func release() {
        descriptor.withLock { descriptor in
            if let held = descriptor {
                close(held)
            }
            descriptor = nil
        }
    }
}
