// The app's delegate: it has the model, as the system also starts the app in
// the background for a push token, and passes on notifications and the Live
// Activity's tokens.

#if os(iOS)
import ActivityKit
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import UIKit
import UserNotifications
import WidgetKit

public final class PhoneDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    let model: PhoneModel
    /// The Live Activities whose tokens the relay is given.
    private var watched: Set<String> = []

    public override init() {
        PhoneFonts.register()
        #if DEBUG
        let services = Demo.name == nil ? PhoneServices.live { UIDevice.current.name } : Demo.services()
        #else
        let services = PhoneServices.live { UIDevice.current.name }
        #endif
        model = PhoneModel(services: services)
        super.init()
    }

    public func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        model.push.readPermission = {
            switch await UNUserNotificationCenter.current().notificationSettings().authorizationStatus {
            case .notDetermined: return .undecided
            case .denied: return .denied
            default:
                UIApplication.shared.registerForRemoteNotifications()
                return .allowed
            }
        }
        model.push.requestPermission = {
            _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
        }
        model.onSummaryChange = { WidgetCenter.shared.reloadAllTimelines() }
        model.onUnpaired = {
            UNUserNotificationCenter.current().removeAllDeliveredNotifications()
            Self.endActivities()
        }
        model.runInBackground = { work in
            let task = UIApplication.shared.beginBackgroundTask()
            Task {
                await work()
                UIApplication.shared.endBackgroundTask(task)
            }
        }
        Task { await model.push.refresh() }
        watchActivities()
        return true
    }

    // MARK: Notifications

    public func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        model.push.setToken(token, for: .alert)
    }

    public func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: any Error) {
        model.push.setToken(nil, for: .alert)
    }

    // These answer through their completion handlers, on the main thread:
    // UIKit ends the app if a tap's is called on another, as the `async`
    // forms do.

    public nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping @Sendable (UNNotificationPresentationOptions) -> Void
    ) {
        let work = PushReading.work(notification.request.content.userInfo)
        Task { @MainActor in
            // What it's about is on screen already.
            completionHandler(work != nil && model.path.last?.work == work ? [] : [.banner, .list, .sound])
        }
    }

    public nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping @Sendable () -> Void
    ) {
        let work = PushReading.work(response.notification.request.content.userInfo)
        Task { @MainActor in
            if let work {
                model.show(work)
            }
            completionHandler()
        }
    }

    // MARK: The Live Activity

    private func watchActivities() {
        Task {
            for await token in Activity<WorkActivityAttributes>.pushToStartTokenUpdates {
                model.push.setToken(token, for: .activityStart)
            }
        }
        if keepNewestActivity() == nil {
            model.push.setToken(nil, for: .activity)
        }
        Task {
            for await activity in Activity<WorkActivityAttributes>.activityUpdates {
                keepNewestActivity(activity)
            }
        }
        // The updates leave out an activity that was there before the app
        // launched, and can miss one while the app is suspended.
        Task {
            for await _ in NotificationCenter.default.notifications(named: UIApplication.didBecomeActiveNotification).map({ _ in () }) {
                keepNewestActivity()
            }
        }
    }

    /// Watches the newest Live Activity and removes the others: there's one
    /// at most. Returns the one that stays.
    @discardableResult
    private func keepNewestActivity(_ started: Activity<WorkActivityAttributes>? = nil) -> Activity<WorkActivityAttributes>? {
        var activities = Activity<WorkActivityAttributes>.activities
        if let started, !activities.contains(where: { $0.id == started.id }) {
            activities.append(started)
        }
        // Each push moves this date on.
        let newest = activities.filter { $0.activityState != .ended && $0.activityState != .dismissed }
            .max { ($0.content.staleDate ?? .distantPast) < ($1.content.staleDate ?? .distantPast) }
        Self.end(activities.map(\.id).filter { $0 != newest?.id })
        if let newest, watched.insert(newest.id).inserted {
            watch(newest)
        }
        return newest
    }

    /// Gives the relay an activity's token until it's over.
    private func watch(_ activity: Activity<WorkActivityAttributes>) {
        guard model.link != nil else {
            return Self.end([activity.id])
        }
        let tokens = Task {
            var last: Data?
            for await token in activity.pushTokenUpdates {
                last = token
                model.push.setToken(token, for: .activity)
            }
            return last
        }
        Task {
            for await state in activity.activityStateUpdates where state == .ended || state == .dismissed {
                break
            }
            tokens.cancel()
            // One that started since has a token of its own there.
            if let last = await tokens.value {
                model.push.dropToken(last, for: .activity)
            }
        }
    }

    /// Ends the ones there are now, not one a later pairing starts.
    private static func endActivities() {
        end(Activity<WorkActivityAttributes>.activities.map(\.id))
    }

    private nonisolated static func end(_ ids: [String]) {
        Task {
            for activity in Activity<WorkActivityAttributes>.activities where ids.contains(activity.id) {
                await activity.end(nil, dismissalPolicy: .immediate)
            }
        }
    }
}
#endif
