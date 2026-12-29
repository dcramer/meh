import UIKit

@MainActor
final class Awake {
    private static let atMost: TimeInterval = 20
    private static let deliverAtMost: TimeInterval = 25
    private var staying: Task<Void, Never>?

    func stays(for gateway: Gateway) {
        let app = UIApplication.shared
        let held = app.beginBackgroundTask(withName: "staying awake")
        staying?.cancel()
        let until = ContinuousClock.now + .seconds(Self.atMost)
        staying = Task {
            if gateway.outboxWaiting > 0 {
                let left = min(Self.deliverAtMost, max(0, app.backgroundTimeRemaining - 4))
                let drained = await gateway.flushOutbox(for: .seconds(left))
                if !drained, !Task.isCancelled {
                    BackgroundDelivery.schedule()
                }
            }
            let allowed = ContinuousClock.now + .seconds(min(Self.atMost, max(0, app.backgroundTimeRemaining - 5)))
            try? await Task.sleep(until: min(until, allowed))
            if !Task.isCancelled {
                _ = try? await gateway.ask(["ask": "falls_asleep"])
                try? await Task.sleep(for: .milliseconds(500))
            }
            app.endBackgroundTask(held)
        }
    }

    func isInFront() {
        staying?.cancel()
        BackgroundDelivery.cancel()
    }
}
