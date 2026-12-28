import EspalierPhone
import SwiftUI

/// Espalier for iPhone's entry point. The scene, the delegate, and
/// everything else live in EspalierPhone.
@main
struct EspalierPhoneApp: App {
    @UIApplicationDelegateAdaptor(PhoneDelegate.self) private var delegate

    var body: some Scene {
        EspalierPhoneScene(delegate: delegate)
    }
}
