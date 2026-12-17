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
        Text(shot?.screen.rawValue ?? "meh")
            .font(.pageTitle)
            .foregroundStyle(look.text)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(look.ink)
            .preferredColorScheme(shot?.scheme)
            .task {
                for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                    Platform.fit(scene)
                }
                await shot?.take()
            }
    }
}
