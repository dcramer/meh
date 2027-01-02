import SwiftUI
import UserNotifications

@main
struct MehApp: App {
    @UIApplicationDelegateAdaptor(Delegate.self) private var delegate
    @State private var gateway: Gateway
    @Environment(\.scenePhase) private var phase

    init() {
        let gateway = Gateway(home: Gateway.home)
        _gateway = State(initialValue: gateway)
        Notifications.shared.start(gateway: gateway)
        PushRegistration.shared.start(gateway: gateway)
        BackgroundDelivery.gateway = gateway
    }

    var body: some Scene {
        WindowGroup {
            Root(shot: Shot.asked)
                .environment(gateway)
                .onAppear {
                    Drive.opened = { gateway.heard(link: $0) }
                    Drive.start()
                }
                .onOpenURL { url in gateway.heard(link: url) }
                .onChange(of: phase, initial: true) { was, phase in
                    if phase.isInFront {
                        gateway.awake.isInFront()
                        gateway.sayZone()
                        Notifications.shared.sayIfAllowed()
                        Task { await gateway.lock.isBack() }
                        gateway.speech.front()
                    } else if was != phase {
                        gateway.keepDrafts()
                        gateway.tell(["ask": "in_back"])
                        if phase == .background {
                            gateway.lock.leaves()
                            gateway.speech.back()
                            gateway.tell(["ask": "leaving"])
                            gateway.awake.stays(for: gateway)
                        }
                    }
                }
        }
    }
}

extension ScenePhase {
    var isInFront: Bool { self == .active || Shot.asked != nil }
}
final class Delegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        UNUserNotificationCenter.current().delegate = Notifications.shared
        BackgroundDelivery.register()
        return true
    }

    func application(
        _ application: UIApplication,
        supportedInterfaceOrientationsFor window: UIWindow?
    ) -> UIInterfaceOrientationMask {
        Platform.orientations
    }

    func application(
        _ application: UIApplication,
        didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
    ) {
        PushRegistration.shared.received(deviceToken: deviceToken)
    }

    func application(
        _ application: UIApplication,
        didFailToRegisterForRemoteNotificationsWithError error: Error
    ) {
        PushRegistration.shared.registrationFailed(error)
    }

    func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any]
    ) async -> UIBackgroundFetchResult {
        await PushRegistration.shared.handleSilentClear(userInfo: userInfo)
    }
}

struct Root: View {
    let shot: Shot?
    @Environment(Gateway.self) private var gateway
    @Environment(\.colorScheme) private var system
    @Environment(\.dynamicTypeSize) private var systemText
    @Environment(\.scenePhase) private var phase
    @AppStorage("theme") private var chosen = Theme.system
    @AppStorage("other_threads_open") private var otherThreadsOpen = false
    @AppStorage(FoldedSections.key) private var foldedSections = FoldedSections()
    @State private var host: PageHost?
    @State private var acts: Acts?
    @State private var choosing = Choosing()
    @State private var trail = Trail(isAtThreads: Shot.asked?.screen.sidebarOut ?? true)
    @State private var placed = false

    private var theme: Theme { shot == nil ? chosen : .system }

    var body: some View {
        let look = Look.of(theme, shot?.scheme ?? system)
        Group {
            switch gateway.standing {
            case nil:
                look.ink.ignoresSafeArea()
            case .unpaired, .removed:
                PairScreen()
            default:
                if gateway.isRemoved {
                    PairScreen()
                } else if gateway.lock.isOffered, shot == nil || shot?.screen == .lock {
                    LockOffer()
                } else if let host, let acts, placed, gateway.lock.hasOpened {
                    Shell(host: host, acts: acts, listHidden: !(shot?.screen.sidebarOut ?? true), trail: $trail)
                        .overlay { ChoiceMenu(choosing: choosing) }
                } else {
                    look.ink.ignoresSafeArea()
                }
            }
        }
        .environment(\.scenePhase, (gateway.lock.isUp || gateway.isBlocked) ? .inactive : phase)
        .background(look.ink.ignoresSafeArea())
        .background { AppCover(gateway: gateway, lock: gateway.lock, look: look) }
        .environment(\.look, look)
        .environment(\.theme, theme)
        .environment(\.textScale, TextScale(shot?.text ?? systemText))
        .environment(choosing)
        .tint(look.text)
        .preferredColorScheme(theme == .system ? shot?.scheme : look.isDark ? .dark : .light)
        .onChange(of: look) { tellLook(look) }
        .onChange(of: otherThreadsOpen) { gateway.tell(["ask": "other_threads", "open": otherThreadsOpen]) }
        .onChange(of: foldedSections) { tellFolded() }
        .onChange(of: gateway.hasView) { placeFirst() }
        .onChange(of: gateway.profiles.isEmpty) { placeFirst() }
        .onChange(of: gateway.threads.isEmpty) { placeFirst() }
        .onChange(of: gateway.gatewayEpoch) {
            (placed, trail) = (false, Trail())
            placeFirst()
        }
        .onChange(of: gateway.goTo) {
            if let thread = gateway.goTo {
                trail.panel = nil
                trail.go(to: .thread(thread))
                gateway.goTo = nil
            }
        }
        .onChange(of: gateway.goToArtifact) {
            if let target = gateway.goToArtifact {
                trail.panel = nil
                trail.go(to: .artifact(target.id, target.name))
                gateway.goToArtifact = nil
            }
        }
        .onChange(of: gateway.wentOn) {
            guard let next = gateway.wentOn else { return }
            gateway.wentOn = nil
            let isElsewhere = Notifications.shared.wanted != nil || gateway.panelOpen != nil
            guard !isElsewhere, trail.place.thread == next.from else { return }
            if let thread = next.thread { trail.go(to: .thread(thread)) } else { gateway.left = next.project ?? "" }
        }
        .onChange(of: gateway.startOver) {
            if let project = gateway.startOver {
                if !project.isEmpty {
                    UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject)
                }
                trail.panel = nil
                trail.go(to: .newThread)
                gateway.startOver = nil
            }
        }
        .onChange(of: gateway.left) {
            if let project = gateway.left {
                if !project.isEmpty { UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject) }
                trail.place = .newThread
                gateway.left = nil
            }
        }
        .task {
            tellLook(look)
            gateway.tell(["ask": "other_threads", "open": otherThreadsOpen])
            tellFolded()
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

    private func tellFolded() {
        gateway.tell(["ask": "folded_sections", "sections": foldedSections.groups.sorted()])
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
        let named = shot?.thread.flatMap { wanted in
            rows.first { $0.title.localizedCaseInsensitiveContains(wanted) }?.thread
                ?? gateway.threads.first { $0.value.title.localizedCaseInsensitiveContains(wanted) }?.key
        }
        let last = shot == nil ? gateway.last : nil
        let first = named ?? (last == nil ? gateway.needsYou.first ?? rows.first?.thread : last?.thread)
        switch shot?.screen {
        case .new: trail.place = .newThread
        case .profiles: trail.place = .profiles
        case .settings, .profile: trail.place = .settings
        case .devices: trail.place = .devices
        case .connectors: trail.place = .connectors
        case .connector:
            trail.place = gateway.connectors.first.map { .connector($0.id) } ?? .connectors
        case .skills: trail.place = .skills
        case .skillSource:
            trail.place = gateway.skillSources.first.map { .skillSource($0.id) } ?? .skills
        case .extensions: trail.place = .extensions
        case .extensionDetail:
            let rich = gateway.extensions.first { $0.account != nil || !$0.pages.isEmpty || !$0.profiles.isEmpty }
            trail.place = (rich ?? gateway.extensions.first).map { .extensionDetail($0.id) } ?? .extensions
        case .speech: trail.place = .speech
        case .words: trail.place = .words
        case .about: trail.place = .about
        case .credits: trail.place = .credits
        case .licenses: trail.place = .licenses
        case .device:
            let workers = gateway.devices.filter(\.worker)
            let shown = workers.first { !$0.needs.isEmpty } ?? workers.first
            trail.place = shown.map { .device($0.id) } ?? .nothing
        case .notifications: trail.place = .notifications
        case .page: trail.place = .page(Where(page: shot?.panel ?? ""))
        default:
            trail.place = first.map(Place.thread) ?? (last == nil ? .nothing : .newThread)
            if last?.isCovered == false { trail.stay() }
        }
    }

    private var state: String {
        let standing = gateway.standing.map { "\($0)" } ?? "starting"
        return "standing \(standing), placed \(placed), page loaded \(host?.loaded == true), at \(trail), waiting \(gateway.pageWaiting)"
    }

    private var showsThread: Bool {
        guard gateway.standing == .online, placed, host?.loaded == true else { return false }
        return trail.place.thread.map { gateway.pageWaiting[$0] == "no" } ?? true
    }

    private var isReady: Bool {
        guard let shot else { return false }
        switch shot.screen {
        case .pair:
            return gateway.standing == .unpaired
        case .thread, .sidebar, .jump:
            if gateway.isBlocked { return true }
            if shot.say != nil, !ShotMarks.answered { return false }
            return showsThread
        case .page:
            return ShotMarks.hasTapped && (trail.place.thread == nil ? gateway.looks.hasAnswered : showsThread)
        case .live:
            return ShotMarks.showsLive
        case .panel:
            return gateway.looks.hasAnswered
        case .lock:
            return gateway.standing == .online && gateway.lock.isOffered
        case .locked:
            return gateway.lock.isUp && !gateway.lock.isChecking
        case .profiles:
            return gateway.usage?.isKnown == true
        case .limits:
            return gateway.usage?.isKnown == true && gateway.showsUsage != nil
        case .profile:
            if case .profile = trail.place { return gateway.usage?.isKnown == true && placed }
            return false
        case .device:
            if case .device(let id) = trail.place {
                return gateway.standing == .online && placed && gateway.deviceLoad?.device == id
                    && gateway.deviceLoad?.report != nil
            }
            return false
        case .settings, .devices, .connectors, .connector, .skills, .skillSource, .extensions, .extensionDetail:
            return (gateway.standing == .online || gateway.devicesAreOld) && placed
        case .licenses:
            return ShotMarks.showsLicenses
        case .new, .speech, .words, .about, .credits, .notifications:
            return gateway.standing == .online && placed
        }
    }
}
