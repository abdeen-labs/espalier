import EspalierSupport

/// Runs `body` and waits for it, but no longer than `limit`: then it's
/// cancelled, and this returns without waiting for it to end (git or a
/// connection may take its time to).
@MainActor
func wait(atMost limit: Duration, _ scheduler: any Scheduler, for body: @escaping @MainActor () async -> Void) async {
    let work = Task { await body() }
    let (ends, end) = AsyncStream.makeStream(of: Void.self)
    let finish = Task {
        await work.value
        end.yield()
    }
    let timer = Task {
        try await scheduler.sleep(for: limit)
        end.yield()
    }
    for await _ in ends {
        break
    }
    timer.cancel()
    finish.cancel()
    work.cancel()
}
