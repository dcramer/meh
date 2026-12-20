import SwiftUI
import UserNotifications

@main
struct MehApp: App {
    @UIApplicationDelegateAdaptor(Delegate.self) private var delegate
    @State private var gateway = Gateway(home: Gateway.home)
    @State private var leaving: Task<Void, Never>?
    @Environment(\.scenePhase) private var phase

    private static let staysAwake: TimeInterval = 20

    init() {
        Theme.keepTheChoiceOfBefore()
    }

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
                .onChange(of: phase, initial: Shot.asked != nil) {
                    if phase.isInFront {
                        leaving?.cancel()
                        gateway.sayZone()
                        Task { await gateway.lock.isBack() }
                        gateway.speech.front()
                    } else {
                        if phase == .background { gateway.lock.leaves() }
                        gateway.tell(["ask": "in_back"])
                        gateway.keepDrafts()
                    }
                    if phase == .background, !phase.isInFront {
                        gateway.speech.back()
                        leave()
                    }
                }
        }
    }
}

extension ScenePhase {
    var isInFront: Bool { self == .active || Shot.asked != nil }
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
    @Environment(\.scenePhase) private var phase
    @AppStorage("theme") private var chosen = Theme.system
    @State private var host: PageHost?
    @State private var acts: Acts?
    @State private var trail = Trail(isAtThreads: Shot.asked?.screen.sidebarOut ?? true)
    @State private var placed = false

    private var theme: Theme { shot == nil ? chosen : .system }

    var body: some View {
        let look = Look.of(theme, shot?.scheme ?? system)
        Group {
            switch gateway.standing {
            case .starting:
                look.ink.ignoresSafeArea()
            case .unpaired, .removed:
                PairScreen()
            default:
                if gateway.lock.isOffered, shot == nil || shot?.screen == .lock {
                    LockOffer()
                } else if let host, let acts, placed, gateway.lock.hasOpened {
                    Shell(host: host, acts: acts, listHidden: !(shot?.screen.sidebarOut ?? true), trail: $trail)
                } else {
                    look.ink.ignoresSafeArea()
                }
            }
        }
        .environment(\.scenePhase, gateway.lock.isUp ? .inactive : phase)
        .background { LockCover(lock: gateway.lock, look: look) }
        .environment(\.look, look)
        .tint(look.text)
        .preferredColorScheme(theme == .system ? shot?.scheme : look.isDark ? .dark : .light)
        .onChange(of: look) { tellLook(look) }
        .onChange(of: gateway.hasView) { placeFirst() }
        .onChange(of: gateway.profiles.isEmpty) { placeFirst() }
        .onChange(of: gateway.threads.isEmpty) { placeFirst() }
        .onChange(of: gateway.standing) {
            if gateway.standing == .unpaired { placed = false }
        }
        .onChange(of: gateway.goTo) {
            if let thread = gateway.goTo {
                trail.go(to: .thread(thread))
                gateway.goTo = nil
            }
        }
        .onChange(of: gateway.startOver) {
            if let project = gateway.startOver {
                UserDefaults.standard.set(project, forKey: "lastProject")
                trail.go(to: .newThread)
                gateway.startOver = nil
            }
        }
        .task {
            tellLook(look)
            host = PageHost(gateway: gateway)
            acts = Acts(gateway: gateway)
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                Platform.fit(scene, to: shot.map { $0.size ?? Platform.phoneSize })
            }
            placeFirst()
            if shot?.screen == .locked {
                gateway.tell(["ask": "choose_lock", "on": true])
                gateway.tell(["ask": "lock"])
            }
            await shot?.take(when: { isReady }, saying: { state })
        }
    }

    private func tellLook(_ look: Look) {
        gateway.tell(["ask": "theme", "theme": theme.rawValue, "dark": look.isDark])
    }

    private func placeFirst() {
        if shot?.screen == .profile, let first = gateway.profiles.first {
            placed = true
            trail.place = .profile(first.id)
            return
        }
        guard gateway.hasView, !placed || trail.place == .nothing else { return }
        placed = true
        let rows = gateway.sections.flatMap(\.rows)
        let named = shot?.thread.flatMap { wanted in rows.first { $0.title.localizedCaseInsensitiveContains(wanted) } }
        let first = named?.thread ?? gateway.needsYou.first ?? rows.first?.thread
        switch shot?.screen {
        case .new: trail.place = .newThread
        case .usage: trail.place = .usage
        case .settings: trail.place = .settings
        case .devices: trail.place = .devices
        case .profile: trail.place = gateway.profiles.first.map { .profile($0.id) } ?? .settings
        case .notifications: trail.place = .notifications
        default: trail.place = first.map(Place.thread) ?? .nothing
        }
    }

    private var state: String {
        "standing \(gateway.standing), placed \(placed), page loaded \(host?.loaded == true), at \(trail), waiting \(gateway.pageWaiting)"
    }

    private var isReady: Bool {
        guard let shot else { return false }
        switch shot.screen {
        case .pair:
            return gateway.standing == .unpaired
        case .thread, .sidebar, .jump:
            guard gateway.standing == .online, placed, host?.loaded == true else { return false }
            if shot.say != nil, !ShotMarks.answered { return false }
            if case .thread(let thread) = trail.place { return gateway.pageWaiting[thread] == "no" }
            return true
        case .live:
            return ShotMarks.showsLive
        case .lock:
            return gateway.standing == .online && gateway.lock.isOffered
        case .locked:
            return gateway.lock.isUp && !gateway.lock.isChecking
        case .usage:
            return gateway.usage.map { !$0.asking } ?? false
        case .profile:
            if case .profile = trail.place { return gateway.standing == .online && placed }
            return false
        case .new, .settings, .devices, .notifications:
            return gateway.standing == .online && placed
        }
    }
}
