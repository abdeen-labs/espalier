// The app's window: Home with its screens over it, or pairing, and what's
// asked in a card over either.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

/// The app's scene.
public struct EspalierPhoneScene: Scene {
    private let delegate: PhoneDelegate

    public init(delegate: PhoneDelegate) {
        self.delegate = delegate
    }

    public var body: some Scene {
        WindowGroup {
            #if DEBUG
            if Demo.name == "tour" || DemoTour.isRunning {
                DemoTour()
            } else {
                RootView(model: delegate.model)
            }
            #else
            RootView(model: delegate.model)
            #endif
        }
    }
}

struct RootView: View {
    @Bindable var model: PhoneModel
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        ZStack {
            if let link = model.link {
                NavigationStack(path: $model.path) {
                    HomeScreen(model: model, link: link)
                        .modifier(ScreenChrome())
                        .navigationDestination(for: Route.self) { route in
                            screen(route, link)
                                .modifier(ScreenChrome())
                        }
                }
                .id(link.pairing.id)
                .transition(.opacity)
            } else {
                PairScreen(model: model, isOverHome: false)
                    .transition(.opacity)
            }
            if let question = model.question {
                QuestionView(question: question, model: model)
                    .transition(.opacity.combined(with: .scale(scale: 1.03)))
                    .zIndex(1)
            }
            #if DEBUG
            Demo.gallery
            #endif
        }
        .motion(Motion.leave, value: model.question)
        .motion(Motion.arrive, value: model.link == nil)
        .environment(\.theme, model.theme)
        .tint(model.theme.accent)
        .onOpenURL { model.open($0) }
        .onChange(of: scenePhase, initial: true) { _, phase in
            switch phase {
            case .active: model.setActive(true)
            case .background: model.setActive(false)
            default: break
            }
        }
        #if DEBUG
        .task { await Demo.open(model) { ReaderController.last?.scrollView } }
        #endif
    }

    @ViewBuilder
    private func screen(_ route: Route, _ link: LinkModel) -> some View {
        switch route {
        case .work(let work): WorkScreen(model: model, link: link, work: work)
        case .commit(let work, let sha): CommitScreen(model: model, link: link, work: work, sha: sha)
        case .reader(let work, let commit, let file): ReaderScreen(model: model, link: link, work: work, sha: commit, start: file)
        case .settings: SettingsScreen(model: model, link: link)
        case .licenses: LicensesScreen(model: model)
        case .pair: PairScreen(model: model, isOverHome: true)
        }
    }
}

/// The app has bars of its own; a swipe from the side still goes back.
private struct ScreenChrome: ViewModifier {
    func body(content: Content) -> some View {
        content
            .toolbarVisibility(.hidden, for: .navigationBar)
            .background(SwipeBack())
    }
}

private struct SwipeBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Controller {
        Controller()
    }

    func updateUIViewController(_ controller: Controller, context: Context) {}

    final class Controller: UIViewController, UIGestureRecognizerDelegate {
        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            navigationController?.interactivePopGestureRecognizer?.delegate = self
            navigationController?.interactivePopGestureRecognizer?.isEnabled = true
        }

        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            (navigationController?.viewControllers.count ?? 0) > 1
        }
    }
}

/// What's asked, in words.
private struct QuestionView: View {
    let question: PhoneQuestion
    let model: PhoneModel

    var body: some View {
        switch question {
        case .pair(let code, let replacing):
            QuestionCard(
                title: "Pair with \(code.macName)?",
                message: "Only pair with a code you just generated on your Mac."
                    + (replacing.map { " This replaces \($0) and deletes its cached data from this iPhone." } ?? ""),
                cancel: dismiss
            ) {
                Button("Pair") { model.pair(with: code) }
                    .buttonStyle(.pillow)
                Button("Cancel", action: dismiss)
                    .buttonStyle(.quietPillow)
            }
        case .unpair(let name):
            QuestionCard(
                title: "Unpair from \(name)?", message: "All cached data from \(name) will be deleted from this iPhone. You can pair again anytime by scanning a new code.", cancel: dismiss
            ) {
                Button("Unpair") { model.end(.byUser) }
                    .buttonStyle(PillowButtonStyle(kind: .destructive))
                Button("Cancel", action: dismiss)
                    .buttonStyle(.quietPillow)
            }
        case .notifications:
            QuestionCard(
                title: "Enable Notifications?", message: "Get notified when changes pause, checks fail, or a rebase stops.", cancel: dismiss
            ) {
                Button("Turn On Notifications") {
                    dismiss()
                    Task { await model.push.ask() }
                }
                .buttonStyle(.pillow)
                Button("Not Now", action: dismiss)
                    .buttonStyle(.quietPillow)
            }
        case .badLink:
            QuestionCard(title: "Invalid Pairing Code", message: "Open Settings \u{25B8} iPhone in Espalier on your Mac to generate a new code.", cancel: dismiss) {
                Button("OK", action: dismiss)
                    .buttonStyle(.pillow)
            }
        }
    }

    private func dismiss() {
        model.question = nil
    }
}
#endif
