// Many of the demo's screens and states in one launch, for screenshots:
// `-demo tour -demo-steps "home:dark:white:cool,work:light:::big,work::::wide"`,
// each step a screen, its appearance, palette, background tint, and `big`
// text or `wide` for landscape.
// It writes the step on screen to Documents/tour-at, and goes on once
// there's a Documents/tour-go with that step's number.

#if DEBUG && os(iOS)
import EspalierPhoneDesign
import SwiftUI

struct DemoTour: View {
    struct Step {
        var name: String
        var isDark: Bool
        var palette: String?
        var background: String?
        var size: DynamicTypeSize
        var isWide: Bool

        init(_ text: Substring) {
            let parts = text.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
            func part(_ index: Int) -> String? {
                parts.indices.contains(index) && !parts[index].isEmpty ? parts[index] : nil
            }
            name = part(0) ?? "home"
            isDark = part(1) == "dark"
            palette = part(2)
            background = part(3)
            size = part(4) == "big" ? .accessibility2 : .large
            isWide = part(4) == "wide"
        }
    }

    private(set) static var isRunning = false
    @State private var step: Step?
    @State private var model: PhoneModel?
    @State private var index = 0

    var body: some View {
        ZStack {
            if let step, let model {
                RootView(model: model)
                    .id(index)
                    .dynamicTypeSize(step.size)
                    .preferredColorScheme(step.isDark ? .dark : .light)
            }
        }
        .task { await run() }
    }

    private func run() async {
        guard !Self.isRunning else {
            return
        }
        Self.isRunning = true
        let steps = (UserDefaults.standard.string(forKey: "demo-steps") ?? "").split(separator: ",").map(Step.init)
        let go = URL.documentsDirectory.appending(component: "tour-go")
        for (index, next) in steps.enumerated() {
            model?.setActive(false)
            Demo.begin(next)
            let new = PhoneModel(services: Demo.services())
            new.setActive(true)
            (step, model, self.index) = (next, new, index)
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                scene.requestGeometryUpdate(.iOS(interfaceOrientations: next.isWide ? .landscapeRight : .portrait))
            }
            // For what loads and moves to come to rest.
            try? await Task.sleep(for: .seconds(3))
            say("\(index)")
            while (try? String(contentsOf: go, encoding: .utf8)) != "\(index)" {
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        say("done")
    }

    private func say(_ text: String) {
        try? Data(text.utf8).write(to: .documentsDirectory.appending(component: "tour-at"))
    }
}
#endif
