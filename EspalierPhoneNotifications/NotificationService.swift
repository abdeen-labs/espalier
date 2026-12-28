import EspalierLink
import EspalierPhoneData
import UserNotifications

/// Opens a notification's sealed text as it arrives. One it can't open shows
/// as the relay sent it, in plain words that say nothing of the work.
final class NotificationService: UNNotificationServiceExtension {
    override func didReceive(_ request: UNNotificationRequest, withContentHandler show: @escaping (UNNotificationContent) -> Void) {
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent,
              let alert = PushReading.alert(content.userInfo, pairing: KeychainPairingStore().load())
        else {
            return show(request.content)
        }
        content.title = alert.title
        content.body = alert.body
        content.userInfo[PushReading.sealedKey] = nil
        if let work = alert.work {
            content.userInfo[PushReading.workKey] = work.rawValue
            content.threadIdentifier = work.rawValue
        }
        show(content)
    }
}
