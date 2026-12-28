// The demo mode, for development: `-demo <screen>` opens the app on sample
// data at a screen or in a state, against a Mac in this process. Looks are
// chosen with `-demo-palette` and `-demo-background`. `-demo tour` goes
// through many in one launch (DemoTour.swift).

#if DEBUG && os(iOS)
import ActivityKit
import EspalierLink
import EspalierPhoneData
import EspalierPhoneWidgets
import EspalierPhoneDesign
import SwiftUI
import UIKit
import UserNotifications

enum Demo {
    /// The screen or state named at launch; nil outside the demo.
    private(set) static var name = UserDefaults.standard.string(forKey: "demo")
    private static var palette = UserDefaults.standard.string(forKey: "demo-palette")
    private static var background = UserDefaults.standard.string(forKey: "demo-background")

    static var cameraPicture: String? {
        name == "pair" ? mac.code.url.absoluteString : nil
    }

    static var cameraAccess: String? {
        name == "pair-denied" ? "denied" : name == "pair-ask" ? "ask" : nil
    }

    private static var now = Date.now
    private static var mac = LoopbackMac(now: now)
    private static var data = DemoData(now: now)

    /// Starts over at a step of the tour.
    static func begin(_ step: DemoTour.Step) {
        name = step.name
        palette = step.palette
        background = step.background
        now = .now
        mac = LoopbackMac(now: now)
        data = DemoData(now: now)
    }

    static func services() -> PhoneServices {
        let name = name ?? ""
        let start = now.addingTimeInterval(-5 * 3600)
        let isUnpaired = name.hasPrefix("pair") || name == "relay"
        let isShared = ["push", "activity", "widget"].contains(name)
        let pairing = isUnpaired ? nil : try? mac.pair(now: start)
        prepare(name)
        let group = isShared ? SharedStore() : SharedStore(directory: .temporaryDirectory)
        let defaults = UserDefaults(suiteName: "demo") ?? .standard
        defaults.set(palette, forKey: PhoneModel.paletteKey)
        defaults.set(background, forKey: PhoneModel.backgroundKey)
        let pairings: any PairingStoring = isShared ? KeychainPairingStore() : MemoryPairingStore(pairing)
        if isShared, let pairing {
            try? pairings.save(pairing)
        }
        return PhoneServices(
            connect: { [mac] endpoint in
                if name == "relay" { RelayConnection(endpoint) } else { mac.connect(endpoint) }
            },
            pairings: pairings,
            cacheDirectory: .temporaryDirectory.appending(component: UUID().uuidString),
            shared: group,
            defaults: defaults,
            sleep: { duration in try await Task.sleep(for: name == "failed-timeout" ? .milliseconds(200) : duration) },
            reachability: { AsyncStream { $0.yield(name != "offline") } },
            phoneName: { "iPhone" }
        )
    }

    private static func prepare(_ name: String) {
        var board = data.board
        mac.details = [DemoData.harbor: data.harborDetail]
        mac.diff = { data.diff($0) }
        mac.set(data.commit)
        let left = now.addingTimeInterval(-2 * 3600)
        switch name {
        case "asleep", "quit", "gone":
            let past = DemoData(now: left)
            mac.presence = .away(since: left)
            mac.snapshot = LinkSnapshot(
                board: past.board, details: [past.harborDetail], diffs: past.harborFiles.map { file in
                    SnapshotDiff(work: DemoData.harbor, diff: FileDiff(file: file.id, contentID: file.contentID, content: past.diff(file)))
                },
                absence: name == "asleep" ? .asleep : name == "quit" ? .quit : nil
            )
        case "offline", "unreachable":
            mac.presence = .unreachable
        case "waiting":
            board.work += data.waiting
        case "calm":
            board.work = data.needing
        case "empty":
            board.work = []
        case "checking":
            board.work = []
            board.checkingCount = 12
        case "status-off":
            board = Board(asOf: now, work: [], quietRepositoryCount: 0, isStatusOff: true)
        case "reader-long", "measure":
            mac.details[DemoData.harbor]?.files = data.longFiles
        case "pair-failed":
            mac.presence = .refused(.noChannel)
        default:
            break
        }
        mac.board = board
    }

    /// Goes to the screen named at launch.
    static func open(_ model: PhoneModel, controller: () -> UIScrollView?) async {
        guard let name else {
            return
        }
        func settle(_ milliseconds: Int = 500) async {
            try? await Task.sleep(for: .milliseconds(milliseconds))
        }
        let work = DemoData.harbor
        let store = FileID(rawValue: "Harbor/Stores/TideStore.swift")
        switch name {
        case "work", "commits", "work-menu": model.path = [.work(work)]
        case "work-viewed":
            model.path = [.work(work)]
            await settle(600)
            for file in model.link?.details[work]?.files ?? [] {
                model.link?.setViewed(true, work: work, file: file.id, contentID: file.contentID)
            }
        case "commit": model.path = [.work(work), .commit(work, sha: data.commits[0].sha)]
        case "commit-reader": model.path = [.work(work), .commit(work, sha: data.commits[0].sha), .reader(work, commit: data.commits[0].sha, file: nil)]
        case "reader": model.path = [.work(work), .reader(work, commit: nil, file: store)]
        case "reader-select":
            model.path = [.work(work), .reader(work, commit: nil, file: store)]
            await settle(1500)
            (controller() as? DiffScrollView)?.selectForDemo()
        case "reader-newer":
            model.path = [.work(work), .reader(work, commit: nil, file: store)]
            await settle(1200)
            if let index = mac.details[work]?.files.firstIndex(where: { $0.id == store }) {
                mac.details[work]?.files[index].contentID = "2"
                mac.details[work]?.asOf = .now
                mac.say(.work(mac.details[work]!))
            }
        case "reader-image": model.path = [.work(work), .reader(work, commit: nil, file: FileID(rawValue: "Harbor/Resources/wave.png"))]
        case "reader-other": model.path = [.work(work), .reader(work, commit: nil, file: FileID(rawValue: "Harbor/Resources/tides.bin"))]
        case "reader-readme": model.path = [.work(work), .reader(work, commit: nil, file: FileID(rawValue: "README.md"))]
        case "reader-failed":
            mac.diff = { _ in nil }
            model.path = [.work(work), .reader(work, commit: nil, file: store)]
        case "reader-long": model.path = [.work(work), .reader(work, commit: nil, file: FileID(rawValue: "Sources/Long.swift"))]
        case "measure":
            model.path = [.work(work), .reader(work, commit: nil, file: FileID(rawValue: "Sources/Start.swift"))]
            await settle(1500)
            if let view = controller() {
                await ScrollMeter(view).run()
            }
        case "settings": model.path = [.settings]
        case "licenses": model.path = [.settings, .licenses]
        case "pair-link": model.open(mac.code.url)
        case "replace": model.path = [.settings]; model.open(LoopbackMac(name: "Mac Studio", now: now).code.url)
        case "unpair": model.path = [.settings]; model.question = .unpair(macName: mac.name)
        case "ask-notifications": model.question = .notifications
        case "bad-link": model.question = .badLink
        case "pairing", "pair-progress":
            mac.presence = .away(since: nil)
            model.pair(with: mac.code)
        case "pair-failed": model.pair(with: mac.code)
        case "unpaired-by-mac":
            await settle()
            mac.say(.unpaired)
        case "unreachable":
            for _ in 1..<LinkModel.failureLimit {
                await settle(300)
                mac.become(.unreachable)
            }
        case "relay": await useRelay(model)
        case "push": await receivePush()
        case "activity": await startActivity()
        default: break
        }
    }

    /// Pairs over a real relay, reads some work, and unpairs.
    private static func useRelay(_ model: PhoneModel) async {
        guard let relay = UserDefaults.standard.string(forKey: "demo-relay").flatMap(URL.init(string:)) else {
            return
        }
        let mac = RelayMac(relay: relay, data: data)
        func wait(_ what: String, _ condition: () -> Bool) async {
            for _ in 0..<100 where !condition() {
                try? await Task.sleep(for: .milliseconds(100))
            }
            mac.note("\(what): \(condition())")
        }
        await mac.start()
        model.pair(with: mac.code)
        await wait("paired") { model.link != nil }
        await wait("live with a board") { model.link?.status == .live && model.link?.board != nil }
        model.path = [.work(DemoData.harbor), .reader(DemoData.harbor, commit: nil, file: nil)]
        await wait("the work came") { model.link?.details[DemoData.harbor] != nil }
        try? await Task.sleep(for: .seconds(4))
        model.end(.byUser)
        await model.settle()
        await wait("unpaired") { model.link == nil }
    }

    // MARK: Pushes

    private static func seal(_ value: some Encodable) -> String {
        guard let pairing = mac.pairing else {
            return ""
        }
        return (try? LinkCipher(pairing, side: .mac).seal(value, as: .push))?.base64EncodedString() ?? ""
    }

    /// Leaves a payload for `simctl push` in the app's Documents, takes quiet
    /// notifications, which need no permission, and writes down what's
    /// delivered.
    private static func receivePush() async {
        let center = UNUserNotificationCenter.current()
        center.removeAllDeliveredNotifications()
        _ = try? await center.requestAuthorization(options: [.alert, .sound, .provisional])
        writePush()
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(1))
            let lines = await center.deliveredNotifications().map { notification in
                let content = notification.request.content
                return "\(content.title) | \(content.body) | \(content.userInfo.keys.compactMap { $0 as? String }.sorted())"
            }
            try? Data(lines.joined(separator: "\n").utf8).write(to: .documentsDirectory.appending(component: "delivered.txt"))
        }
    }

    /// Writes the payload, sealed as the Mac seals it.
    private static func writePush() {
        let content = AlertContent(
            title: "docs-site has gone quiet", body: "agent/nav changed 9 files, +204 \u{2212}37, and nothing in the last 10 minutes.", work: DemoData.harbor
        )
        let payload: [String: Any] = [
            "aps": ["alert": ["title": "Espalier", "body": "Something changed on your Mac"], "mutable-content": 1, "sound": "default"],
            PushReading.sealedKey: seal(content),
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload) {
            try? data.write(to: .documentsDirectory.appending(component: "push.json"))
        }
    }

    private static var activityContent: EspalierLink.ActivityContent {
        EspalierLink.ActivityContent(asOf: now, macName: mac.name, changingCount: 3, rows: data.changing.map {
            .init(id: $0.id, title: $0.title, head: $0.head, changes: $0.changes)
        })
    }

    /// The widgets' and the Live Activity's views, for `gallery-widgets`
    /// and `gallery-activity`.
    @ViewBuilder
    static var gallery: some View {
        if let page = ["gallery-activity": WidgetGallery.Page.activity, "gallery-widgets": .widgets][name ?? ""] {
            WidgetGallery(page, content: activityContent, summary: SharedSummary(board: data.board, macName: mac.name, isAway: false))
        }
    }

    private static func startActivity() async {
        for activity in Activity<WorkActivityAttributes>.activities {
            await activity.end(nil, dismissalPolicy: .immediate)
        }
        let stale = UserDefaults.standard.double(forKey: "demo-stale")
        _ = try? Activity.request(
            attributes: WorkActivityAttributes(),
            content: ActivityKit.ActivityContent(state: .init(sealed: seal(activityContent)), staleDate: stale > 0 ? now.addingTimeInterval(stale) : nil)
        )
    }

    /// The code as the camera sees it.
    struct CodeCard: View {
        let url: String

        var body: some View {
            Image(uiImage: DemoImage.code(url))
                .interpolation(.none)
                .resizable()
                .frame(width: 170, height: 170)
                .padding(15)
                .background(RGBA(0xFFF9EE).color, in: .rect(cornerRadius: 24, style: .continuous))
                .rotationEffect(.degrees(-3))
                .shadow(color: .black.opacity(0.45), radius: 17, y: 12)
        }
    }
}

/// The demo's pictures.
enum DemoImage {
    static func wave(_ color: UInt32) -> Data? {
        let size = CGSize(width: 320, height: 200)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2
        return UIGraphicsImageRenderer(size: size, format: format).pngData { _ in
            let path = UIBezierPath()
            path.move(to: CGPoint(x: 0, y: 120))
            for x in stride(from: 0, through: size.width, by: 4) {
                path.addLine(to: CGPoint(x: x, y: 110 + sin(x / 26) * 34))
            }
            path.addLine(to: CGPoint(x: size.width, y: size.height))
            path.addLine(to: CGPoint(x: 0, y: size.height))
            path.close()
            UIColor(cgColor: RGBA(color).cgColor).setFill()
            path.fill()
        }
    }

    static func code(_ text: String) -> UIImage {
        guard let filter = CIFilter(name: "CIQRCodeGenerator") else {
            return UIImage()
        }
        filter.setValue(Data(text.utf8), forKey: "inputMessage")
        guard let output = filter.outputImage, let image = CIContext().createCGImage(output, from: output.extent) else {
            return UIImage()
        }
        return UIImage(cgImage: image)
    }
}

/// Scrolls the reader from one end to the other at a flick's speed, and
/// measures its frames.
final class ScrollMeter: NSObject {
    private let view: UIScrollView
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var frames: [Double] = []
    private var work: [Double] = []
    private var done: CheckedContinuation<Void, Never>?
    /// Points a second.
    private let speed: CGFloat = 6000

    init(_ view: UIScrollView) {
        self.view = view
    }

    func run() async {
        view.contentOffset.y = 0
        await withCheckedContinuation { continuation in
            done = continuation
            let link = CADisplayLink(target: self, selector: #selector(step))
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
            link.add(to: .main, forMode: .common)
            self.link = link
        }
        report()
    }

    @objc private func step(_ link: CADisplayLink) {
        if last > 0 {
            frames.append(link.timestamp - last)
            let start = CACurrentMediaTime()
            view.contentOffset.y += speed * (link.timestamp - last)
            view.layoutIfNeeded()
            CATransaction.flush()
            work.append(CACurrentMediaTime() - start)
        }
        last = link.timestamp
        if view.contentOffset.y > view.contentSize.height - view.bounds.height {
            link.invalidate()
            done?.resume()
            done = nil
        }
    }

    private func report() {
        func percentile(_ values: [Double], _ fraction: Double) -> Double {
            let sorted = values.sorted()
            return (sorted.isEmpty ? 0 : sorted[min(sorted.count - 1, Int(Double(sorted.count) * fraction))]) * 1000
        }
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        _ = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        let text = String(
            format: "height %.0f pt, %d frames; frame ms p50 %.1f p95 %.1f p99 %.1f max %.1f; work ms p50 %.2f p95 %.2f p99 %.2f max %.2f; memory %.0f MB",
            view.contentSize.height, frames.count, percentile(frames, 0.5), percentile(frames, 0.95), percentile(frames, 0.99), percentile(frames, 1),
            percentile(work, 0.5), percentile(work, 0.95), percentile(work, 0.99), percentile(work, 1), Double(info.phys_footprint) / 1_048_576
        )
        try? Data(text.utf8).write(to: .documentsDirectory.appending(component: "measure.txt"))
    }
}
#endif
