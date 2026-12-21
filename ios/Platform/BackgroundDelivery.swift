#if !targetEnvironment(macCatalyst)
    import BackgroundTasks
#endif
import Foundation

@MainActor
enum BackgroundDelivery {
    private static let deliverId = "tools.meh.phone.deliver"
    private static let refreshId = "tools.meh.phone.refresh"
    static weak var gateway: Gateway?

    static func register() {
        #if !targetEnvironment(macCatalyst)
            for id in [deliverId, refreshId] {
                BGTaskScheduler.shared.register(forTaskWithIdentifier: id, using: nil) { task in
                    Task { @MainActor in
                        run(task)
                    }
                }
            }
        #endif
    }

    static func schedule() {
        #if !targetEnvironment(macCatalyst)
            let processing = BGProcessingTaskRequest(identifier: deliverId)
            processing.requiresNetworkConnectivity = true
            processing.requiresExternalPower = false
            try? BGTaskScheduler.shared.submit(processing)

            let refresh = BGAppRefreshTaskRequest(identifier: refreshId)
            refresh.earliestBeginDate = Date(timeIntervalSinceNow: 60)
            try? BGTaskScheduler.shared.submit(refresh)
        #endif
    }

    static func cancel() {
        #if !targetEnvironment(macCatalyst)
            BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: deliverId)
            BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: refreshId)
        #endif
    }

    #if !targetEnvironment(macCatalyst)
        private static func run(_ task: BGTask) {
            guard let gateway else {
                task.setTaskCompleted(success: true)
                return
            }
            var completed = false
            let finish: @MainActor (Bool) -> Void = { success in
                guard !completed else { return }
                completed = true
                task.setTaskCompleted(success: success)
            }
            let work = Task { @MainActor in
                let drained = await gateway.flushOutbox(for: .seconds(25))
                _ = try? await gateway.ask(["ask": "falls_asleep"])
                if !drained, gateway.outboxWaiting > 0 {
                    schedule()
                }
                finish(drained)
            }
            task.expirationHandler = {
                work.cancel()
                Task { @MainActor in
                    if gateway.outboxWaiting > 0 {
                        schedule()
                    }
                    _ = try? await gateway.ask(["ask": "falls_asleep"])
                    finish(false)
                }
            }
        }
    #endif
}
