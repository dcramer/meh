import SwiftUI

@main
struct MehApp: App {
    var body: some Scene {
        WindowGroup {
            Root(shot: Shot.asked)
        }
    }
}

struct Root: View {
    let shot: Shot?
    @Environment(\.colorScheme) private var system

    var body: some View {
        let scheme = shot?.scheme ?? system
        let look = Look.of(scheme)
        Shell(sidebarOut: shot?.screen != .thread)
            .environment(\.look, look)
            .preferredColorScheme(shot?.scheme)
            .task {
                for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                    Platform.fit(scene)
                }
                await shot?.take()
            }
    }
}
