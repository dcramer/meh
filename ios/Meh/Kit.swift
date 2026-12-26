import GameController
import SwiftUI

extension EnvironmentValues {
    @Entry var look: Look = .mehDark
    @Entry var theme: Theme = .system
    @Entry var isOutOfSight = false
}

enum Motion {
    static let still = Shot.asked != nil
    static let quick = curve(0.12)
    static let usual = curve(0.2)
    static let slow = curve(0.48)
    static let halfAFlash = Animation.easeInOut(duration: 1.2)
    static let dimmest = 0.3

    private static func curve(_ seconds: Double) -> Animation? {
        still ? nil : .timingCurve(0.2, 0.8, 0.2, 1, duration: seconds)
    }
}

@MainActor
enum Keyboard {
    static var isHardware: Bool { GCKeyboard.coalesced != nil }

    static func dismiss() {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for window in scene.windows {
                window.endEditing(true)
            }
        }
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }
}

@MainActor
@Observable
final class KeyboardWatch {
    private(set) var isShown = false
    private(set) var isOnASheet = false
    @ObservationIgnored nonisolated(unsafe) private var observers: [NSObjectProtocol] = []

    init() {
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: UIResponder.keyboardWillShowNotification, object: nil, queue: .main) { [weak self] note in
                let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect ?? .zero
                MainActor.assumeIsolated { self?.willShow(frame) }
            },
            center.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: .main) { [weak self] note in
                let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect ?? .zero
                MainActor.assumeIsolated { self?.willChange(frame) }
            },
            center.addObserver(forName: UIResponder.keyboardDidHideNotification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.isShown = false }
            },
            center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.isShown = false }
            },
        ]
    }

    deinit {
        for observer in observers {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    private func willShow(_ frame: CGRect) {
        if frame == .zero || intersectsScreen(frame) { shows() }
    }

    private func willChange(_ frame: CGRect) {
        if intersectsScreen(frame) { shows() }
    }

    private func shows() {
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
        let sheets = windows.compactMap { $0.rootViewController?.presentedViewController }
        isOnASheet = sheets.contains(where: \.isTypedIn)
        isShown = true
    }

    private func intersectsScreen(_ frame: CGRect) -> Bool {
        let screenHeight = UIApplication.shared.connectedScenes
            .compactMap { ($0 as? UIWindowScene)?.screen.bounds.height }
            .max() ?? 0
        return frame.height > 1 && frame.minY < screenHeight - 1
    }
}

extension UIViewController {
    fileprivate var isTypedIn: Bool {
        viewIfLoaded?.holdsFirstResponder == true || presentedViewController?.isTypedIn == true
    }
}

extension UIView {
    fileprivate var holdsFirstResponder: Bool {
        isFirstResponder || subviews.contains(where: \.holdsFirstResponder)
    }
}

extension View {
    func named(_ name: String) -> some View {
        accessibilityIdentifier(name)
    }

    func follows<Value: Equatable>(_ value: Value, _ animation: Animation? = Motion.usual) -> some View {
        modifier(Follows(value: value, animation: animation))
    }

    func nativeStackRoot(depth: Int) -> some View {
        modifier(NativeStackRoot(depth: depth))
    }

    func nativePushDestination() -> some View {
        modifier(NativePushDestination())
    }
}

private struct Follows<Value: Equatable>: ViewModifier {
    let value: Value
    let animation: Animation?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content.animation(reduceMotion ? nil : animation, value: value)
    }
}

private struct NativePushDestination: ViewModifier {
    @Environment(\.look) private var look
    @Environment(\.hasKeyboard) private var hasKeyboard

    func body(content: Content) -> some View {
        content
            .toolbar(.hidden, for: .navigationBar)
            .ignoresSafeArea(hasKeyboard ? [] : .keyboard, edges: .bottom)
            .background(InteractivePop(ground: look.ink))
    }
}

private struct NativeStackRoot: ViewModifier {
    let depth: Int
    @Environment(\.look) private var look
    @Environment(\.hasKeyboard) private var hasKeyboard

    func body(content: Content) -> some View {
        content
            .toolbar(.hidden, for: .navigationBar)
            .ignoresSafeArea(hasKeyboard ? [] : .keyboard, edges: .bottom)
            .background(InteractivePop(ground: look.ink, depth: depth))
    }
}

private struct InteractivePop: UIViewControllerRepresentable {
    let ground: Color
    var depth = 0

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIViewController(context: Context) -> Controller {
        let controller = Controller()
        controller.coordinator = context.coordinator
        controller.ground = UIColor(ground)
        return controller
    }

    func updateUIViewController(_ uiViewController: Controller, context: Context) {
        uiViewController.ground = UIColor(ground)
        uiViewController.enable()
        DispatchQueue.main.async { [weak uiViewController] in
            uiViewController?.enable()
        }
    }

    final class Controller: UIViewController {
        weak var coordinator: Coordinator?
        var ground: UIColor?

        override func didMove(toParent parent: UIViewController?) {
            super.didMove(toParent: parent)
            enable()
        }

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            enable()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            enable()
        }

        func enable() {
            guard let nav = navigationController else { return }
            if let ground { nav.view.backgroundColor = ground }
            coordinator?.navigationController = nav
            nav.interactivePopGestureRecognizer?.isEnabled = true
            nav.interactivePopGestureRecognizer?.delegate = coordinator
        }
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        weak var navigationController: UINavigationController?

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let nav = navigationController else { return false }
            return nav.viewControllers.count > 1 && nav.transitionCoordinator == nil
        }
    }
}

struct Press: ButtonStyle {
    var whenOff = 1.0
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.7 : isEnabled ? 1 : whenOff)
            .animation(Motion.quick, value: configuration.isPressed)
    }
}

@MainActor @Observable
final class Drawings {
    static let shared = Drawings()
    private static let pixelsToAPoint: CGFloat = 4
    private static let menuSize: CGFloat = 18
    private static let unknown = "puzzle"
    private var brought: [String: UIImage] = [:]

    func hear(_ said: [String: Any]) {
        let drawings = said["drawings"] as? [String: String] ?? [:]
        brought = drawings.compactMapValues { drawing in
            Data(base64Encoded: drawing)
                .flatMap { UIImage(data: $0, scale: Self.pixelsToAPoint) }?
                .withRenderingMode(.alwaysTemplate)
        }
    }

    func inMenu(_ name: String) -> Image {
        guard let its = brought[name] ?? UIImage(named: name) ?? UIImage(named: Self.unknown) else { return image(name) }
        let size = CGSize(width: Self.menuSize, height: Self.menuSize)
        let drawn = UIGraphicsImageRenderer(size: size).image { _ in its.draw(in: CGRect(origin: .zero, size: size)) }
        return Image(uiImage: drawn.withRenderingMode(.alwaysTemplate))
    }

    func image(_ name: String) -> Image {
        if let drawing = brought[name] { return Image(uiImage: drawing) }
        let isUnknown = !name.isEmpty && UIImage(named: name) == nil
        return Image(isUnknown ? Self.unknown : name)
    }
}

struct Icon: View {
    let name: String
    var size: CGFloat = Size.icon

    var body: some View {
        Drawings.shared.image(name)
            .renderingMode(.template)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct IconButton: View {
    static let around = (Size.row - Size.iconAlone) / 2
    private static let ground: CGFloat = 30

    let icon: String
    let name: String
    var says: String?
    var isOn = false
    var hasNews = false
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Icon(name: icon, size: Size.iconAlone)
                .foregroundStyle(isOn ? look.text : look.quiet)
                .frame(width: Size.row, height: Size.row)
                .background {
                    if isOn {
                        RoundedRectangle(cornerRadius: Rounded.control).fill(look.pick)
                            .frame(width: Self.ground, height: Self.ground)
                    }
                }
                .overlay(alignment: .topTrailing) {
                    if hasNews { StateMark(state: .unread).padding(4) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(says ?? name)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(name)
    }
}

struct StateMark: View {
    let state: RowState
    var working = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isOutOfSight) private var isOutOfSight

    var body: some View {
        Group {
            if working && !isOutOfSight && !reduceMotion && !Motion.still {
                mark.phaseAnimator([1, Motion.dimmest]) { mark, light in
                    mark.opacity(light)
                } animation: { _ in
                    Motion.halfAFlash
                }
            } else {
                mark
            }
        }
        .frame(width: 16, height: 16)
        .geometryGroup()
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private var mark: some View {
        switch state {
        case .needsYou: dot(look.needsYou)
        case .failed: dot(look.failed)
        case .unread: dot(look.news)
        case .working: Icon(name: "ring", size: 11).foregroundStyle(look.ring)
        case .later: Icon(name: "ring-later", size: 11).foregroundStyle(look.ring)
        case .quiet: Color.clear
        }
    }

    private func dot(_ colour: Color) -> some View {
        Circle().fill(colour).frame(width: 8, height: 8)
    }
}

struct FailedLine: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Icon(name: "x")
                .foregroundStyle(look.failed)
                .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
            Text(words)
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct RoundStyle: ButtonStyle {
    var isMain = false
    var isWithin = false
    @Environment(\.talkSize) private var talkSize
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.look) private var look

    func makeBody(configuration: Configuration) -> some View {
        let drawn = isWithin ? talkSize.within : talkSize.height
        let touched = isWithin ? Size.row : talkSize.height
        configuration.label
            .foregroundStyle(!isEnabled ? look.faint : isMain ? look.ink : look.text)
            .frame(width: drawn, height: drawn)
            .background(!isMain ? look.raise : isEnabled ? look.text : look.raise3, in: Circle())
            .frame(width: touched, height: touched)
            .contentShape(Circle())
            .opacity(configuration.isPressed ? 0.7 : 1)
            .animation(Motion.quick, value: configuration.isPressed)
    }
}

struct RoundButton: View {
    let icon: String
    let name: String
    var isMain = false
    let action: () -> Void

    var body: some View {
        Button(action: action) { Icon(name: icon, size: Size.iconAlone) }
            .buttonStyle(RoundStyle(isMain: isMain))
            .accessibilityLabel(name)
            .named(name)
    }
}

struct SendButton: View {
    var isWithin = false
    let isOff: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) { Icon(name: "arrow-up", size: Size.iconAlone) }
            .buttonStyle(RoundStyle(isMain: true, isWithin: isWithin))
            .disabled(isOff)
            .accessibilityLabel("Send")
            .named("Send")
    }
}

struct StopButton: View {
    var isWithin = false
    let hasQueue: Bool
    let isOff: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            RoundedRectangle(cornerRadius: 2).frame(width: 14, height: 14)
        }
        .buttonStyle(RoundStyle(isMain: isWithin, isWithin: isWithin))
        .disabled(isOff)
        .accessibilityLabel(hasQueue ? "Send what's waiting now" : "Stop")
        .named("Stop")
    }
}

struct RowGroup<Rows: View>: View {
    let title: String
    @ViewBuilder var rows: Rows
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title)
                .font(.heading)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: 2) { rows }
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        }
    }
}

struct Ring: View {
    let percent: Int
    let size: CGFloat
    let colour: Color
    var track = Color.clear

    var body: some View {
        ZStack {
            Circle().stroke(track, lineWidth: 2)
            Circle()
                .trim(from: 0, to: Double(percent) / 100)
                .stroke(colour, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .follows(percent)
        .accessibilityHidden(true)
    }
}

struct Panel<Content: View>: View {
    var isChosen = false
    var isSlim = false
    @ViewBuilder var content: Content
    @Environment(\.look) private var look

    var body: some View {
        content
            .padding(.horizontal, 16)
            .padding(.vertical, isSlim ? 0 : 10)
            .frame(maxWidth: .infinity, minHeight: isSlim ? Size.row : 60, alignment: .leading)
            .background(isChosen ? look.raise2 : look.panel)
    }
}

struct IconSegments<Value: Hashable>: View {
    let choices: [(value: Value, icon: String, name: String)]
    @Binding var chosen: Value
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 2) {
            ForEach(choices, id: \.value) { one in
                let isOn = chosen == one.value
                Button {
                    chosen = one.value
                } label: {
                    Icon(name: one.icon, size: Size.iconAlone)
                        .foregroundStyle(isOn ? look.text : look.quiet)
                        .frame(width: Size.row, height: 40)
                        .background(
                            !isOn ? .clear : look.isDark ? look.raise3 : look.ink,
                            in: RoundedRectangle(cornerRadius: Rounded.control))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(one.name)
                .accessibilityAddTraits(isOn ? .isSelected : [])
                .named(one.name)
            }
        }
        .padding(2)
        .background(look.isDark ? look.deep : look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}

struct WordSegments: View {
    let choices: [String]
    @Binding var chosen: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 2) {
            ForEach(choices, id: \.self) { words in
                let isOn = chosen == words
                Button {
                    chosen = words
                } label: {
                    Text(words)
                        .font(.sans(Size.control, isOn ? .semibold : .regular))
                        .foregroundStyle(isOn ? look.text : look.quiet)
                        .frame(maxWidth: .infinity)
                        .holdsText(40)
                        .background(
                            !isOn ? .clear : look.isDark ? look.raise3 : look.ink,
                            in: RoundedRectangle(cornerRadius: Rounded.control))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isOn ? .isSelected : [])
                .named(words)
            }
        }
        .padding(2)
        .background(look.isDark ? look.deep : look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}

struct Switch: View {
    let isOn: Bool
    @Environment(\.look) private var look

    var body: some View {
        Circle()
            .fill(isOn ? look.ink : look.quiet)
            .frame(width: 20, height: 20)
            .padding(3)
            .frame(width: 44, alignment: isOn ? .trailing : .leading)
            .background(isOn ? look.text : look.raise3, in: Capsule())
            .animation(Motion.usual, value: isOn)
            .accessibilityHidden(true)
    }
}

struct Within: View {
    let title: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            Icon(name: "corner-left-up", size: 12)
                .foregroundStyle(look.faint)
            Text(title).lineLimit(1)
        }
    }
}

struct PullRequestIcon: View {
    let pr: PullRequests
    @Environment(\.look) private var look

    var body: some View {
        Icon(name: pr.icon, size: 12).foregroundStyle(look.colour(of: pr.tone))
    }
}
