import SwiftUI
import UserNotifications

@main
struct MehApp: App {
    @UIApplicationDelegateAdaptor(Delegate.self) private var delegate
    @State private var gateway = Gateway(home: Gateway.home)
    @State private var leaving: Task<Void, Never>?
    @Environment(\.scenePhase) private var phase

    private static let staysAwake: TimeInterval = 20

    var body: some Scene {
        WindowGroup {
            Root(shot: Shot.asked)
                .environment(gateway)
                .onAppear {
                    Notifications.shared.watch(gateway)
                    Drive.opened = { gateway.heard(link: $0) }
                    Drive.start()
                }
                .onOpenURL { url in gateway.heard(link: url) }
                .onChange(of: phase) {
                    if phase == .active {
                        leaving?.cancel()
                        gateway.tell(["ask": "in_front"])
                        gateway.speech.front()
                    } else {
                        gateway.tell(["ask": "in_back"])
                        gateway.keepDrafts()
                    }
                    if phase == .background {
                        gateway.speech.back()
                        leave()
                    }
                }
        }
    }
}

extension MehApp {
    private func leave() {
        let app = UIApplication.shared
        let awake = app.beginBackgroundTask(withName: "leaving")
        let gateway = gateway
        leaving?.cancel()
        leaving = Task {
            _ = try? await gateway.ask(["ask": "leaving"])
            let left = min(Self.staysAwake, max(0, app.backgroundTimeRemaining - 5))
            try? await Task.sleep(for: .seconds(left))
            if !Task.isCancelled {
                _ = try? await gateway.ask(["ask": "falls_asleep"])
                try? await Task.sleep(for: .milliseconds(500))
            }
            app.endBackgroundTask(awake)
        }
    }
}

final class Delegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        UNUserNotificationCenter.current().delegate = Notifications.shared
        return true
    }
}

struct Root: View {
    let shot: Shot?
    @Environment(Gateway.self) private var gateway
    @Environment(\.colorScheme) private var system
    @AppStorage("look") private var choice = LookChoice.system.rawValue
    @State private var host: PageHost?
    @State private var acts: Acts?
    @State private var place: Place = .nothing
    @State private var placed = false

    var body: some View {
        let chosen = shot?.scheme ?? LookChoice(rawValue: choice)?.scheme
        let scheme = chosen ?? system
        let look = Look.of(scheme)
        Group {
            switch gateway.standing {
            case .starting:
                look.ink.ignoresSafeArea()
            case .unpaired, .removed:
                PairScreen()
            default:
                if let host, let acts, placed {
                    Shell(host: host, acts: acts, sidebarOut: shot?.screen.sidebarOut ?? true, place: $place)
                } else {
                    look.ink.ignoresSafeArea()
                }
            }
        }
        .environment(\.look, look)
        .tint(look.text)
        .preferredColorScheme(chosen)
        .onChange(of: scheme) { gateway.tell(["ask": "theme", "theme": scheme == .dark ? "dark" : "light"]) }
        .onChange(of: gateway.hasView) { placeFirst() }
        .onChange(of: gateway.threads.isEmpty) { placeFirst() }
        .onChange(of: gateway.standing) {
            if gateway.standing == .unpaired { placed = false }
        }
        .onChange(of: gateway.goTo) {
            if let thread = gateway.goTo {
                place = .thread(thread)
                gateway.goTo = nil
            }
        }
        .onChange(of: gateway.startOver) {
            if let project = gateway.startOver {
                UserDefaults.standard.set(project, forKey: "lastProject")
                place = .newThread
                gateway.startOver = nil
            }
        }
        .onChange(of: Notifications.shared.wanted) {
            if let thread = Notifications.shared.wanted {
                place = .thread(thread)
                Notifications.shared.wanted = nil
            }
        }
        .task {
            gateway.tell(["ask": "theme", "theme": scheme == .dark ? "dark" : "light"])
            host = PageHost(gateway: gateway)
            acts = Acts(gateway: gateway)
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                Platform.fit(scene, to: shot.map { $0.size ?? Platform.phoneSize })
            }
            placeFirst()
            await shot?.take(when: { isReady }, saying: { state })
        }
    }

    private func placeFirst() {
        guard gateway.hasView, !placed || place == .nothing else { return }
        placed = true
        let rows = gateway.sections.flatMap(\.rows)
        let named = shot?.thread.flatMap { wanted in rows.first { $0.title.localizedCaseInsensitiveContains(wanted) } }
        let first = named?.thread ?? gateway.needsYou.first ?? rows.first?.thread
        switch shot?.screen {
        case .new: place = .newThread
        case .usage: place = .usage
        case .settings, .devices: place = .settings
        default: place = first.map(Place.thread) ?? .nothing
        }
    }

    private var state: String {
        "standing \(gateway.standing), placed \(placed), page loaded \(host?.loaded == true), at \(place), waiting \(gateway.pageWaiting)"
    }

    private var isReady: Bool {
        guard let shot else { return false }
        switch shot.screen {
        case .pair:
            return gateway.standing == .unpaired
        case .thread, .sidebar, .jump:
            guard gateway.standing == .online, placed, host?.loaded == true else { return false }
            if shot.say != nil, !ShotMarks.answered { return false }
            if case .thread(let thread) = place { return gateway.pageWaiting[thread] == "no" }
            return true
        case .usage:
            return gateway.usage.map { !$0.asking } ?? false
        case .new, .settings, .devices:
            return gateway.standing == .online && placed
        }
    }
}
