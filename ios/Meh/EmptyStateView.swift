import SwiftUI

struct Empty: View {
    let start: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "") { EmptyView() }
            Spacer()
            VStack(spacing: 14) {
                if !gateway.isSynced {
                    if gateway.standing == .connecting {
                        ProgressView()
                    } else {
                        Text("Waiting for \(gateway.gatewayName ?? "your gateway").")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 24)
                    }
                } else {
                    Text(gateway.threads.isEmpty ? "No threads yet." : gateway.allQuiet)
                        .font(.name(Size.title))
                        .foregroundStyle(look.text)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 24)
                    if gateway.canOperate {
                        PlainButton(words: "New thread", action: start)
                    }
                }
            }
            Spacer()
        }
        .background(look.ink)
    }
}
