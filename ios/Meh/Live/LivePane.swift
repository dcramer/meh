import SwiftUI

struct ScreenRef: Codable, Hashable, Sendable {
    let by: String
    let id: String

    var said: [String: String] { ["by": by, "id": id] }
}

struct OnScreen: Decodable, Equatable, Sendable {
    struct Button: Decodable, Identifiable, Equatable, Sendable {
        let id: String
        let name: String
        let icon: String
        let on: Bool?
        let choices: [Choice]?
        let say: String?
    }

    struct Choice: Decodable, Identifiable, Equatable, Sendable {
        let id: String
        let name: String
        let say: String?
    }

    let by: String
    let id: String
    let title: String
    let about: String
    let address: String?
    let buttons: [Button]?
    let looks: Bool?
    let points: Bool?

    var ref: ScreenRef { ScreenRef(by: by, id: id) }
}

struct OpenScreens: Decodable, Sendable {
    let thread: String
    let open: [OnScreen]
}

struct Pointing: Decodable, Sendable {
    let at: ScreenRef?
}

@MainActor
@Observable
private final class Live {
    @ObservationIgnored let picture = LivePicture()
    private(set) var hasPicture = false
    private(set) var isTyping = false
    private(set) var takesVideo = true

    init() {
        picture.keys.turned = { [weak self] in self?.isTyping = $0 }
    }

    func follow(_ stills: Stills) async {
        do {
            for try await still in stills {
                picture.show(still)
                if !hasPicture { hasPicture = true }
                ShotMarks.showsLive = true
            }
        } catch {
            takesVideo = false
        }
    }

    func types(_ isTyping: Bool) {
        _ = isTyping ? picture.keys.becomeFirstResponder() : picture.keys.resignFirstResponder()
    }
}

private let saysItStartsAfter = Duration.milliseconds(500)
private let aroundThePicture: CGFloat = 12

struct LivePane<Buttons: View>: View {
    let thread: String
    let screen: ScreenRef
    let showMessage: () -> Void
    @ViewBuilder let buttons: Buttons

    @State private var live = Live()
    @State private var last: OnScreen?
    @State private var isSlow = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.scenePhase) private var phase
    @Environment(\.look) private var look

    private struct Watch: Hashable {
        let isSeen: Bool
        let takesVideo: Bool
    }

    private var its: OnScreen? { gateway.screens(of: thread)?.first { $0.ref == screen } }
    private var isClosed: Bool { gateway.screens(of: thread) != nil && its == nil }
    private var title: String { (its ?? last)?.title ?? "" }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader {
                PanelTitle(title: title, subtitle: isClosed ? "Closed" : its?.about).padding(.leading, 8)
                Spacer(minLength: 8)
            } buttons: {
                buttons
            }
            LiveBar(
                its: its, hasPicture: live.hasPicture, isTyping: live.isTyping, isPointing: gateway.pointing == screen,
                does: does, presses: press, types: live.types, points: point, takesPicture: takePicture)
            Picture(view: live.picture, name: title, isOpen: !isClosed)
                .overlay {
                    if isSlow, !live.hasPicture, !isClosed { ProgressView("Starting").font(.control) }
                }
                .padding(aroundThePicture)
                .background(look.raise.ignoresSafeArea(edges: .bottom))
        }
        .task {
            live.picture.does = does
            live.picture.keys.does = does
            try? await Task.sleep(for: saysItStartsAfter)
            isSlow = true
        }
        .task(id: Watch(isSeen: !isClosed && phase.isInFront, takesVideo: live.takesVideo)) {
            guard !isClosed, phase.isInFront else { return }
            await live.follow(gateway.watch(screen, in: thread, takesVideo: live.takesVideo))
        }
        .onChange(of: its, initial: true) {
            if let its { last = its } else { live.types(false) }
            live.picture.looks = its?.looks ?? false
        }
        .onChange(of: gateway.attached[thread, default: []].count) { before, now in
            if now > before { showMessage() }
        }
    }

    private func does(_ input: Input) {
        gateway.tell(["ask": "use_screen", "thread": thread, "screen": screen.said, "inputs": [input]])
    }

    private func point(_ isPointing: Bool) {
        if isPointing { live.types(false) }
        gateway.tell(["ask": "point", "thread": thread, "screen": screen.said, "is_pointing": isPointing])
    }

    private func press(_ button: OnScreen.Button, _ choice: OnScreen.Choice?) {
        guard let words = choice?.say ?? button.say else {
            var input: Input = ["do": "press", "button": button.id]
            input["choice"] = choice?.id
            return does(input)
        }
        gateway.say(words, in: thread)
        showMessage()
    }

    private func takePicture() {
        guard let image = live.picture.still?.image else { return }
        gateway.attach([image], to: thread) { Brought.picture($0, name: "screen.jpg") }
    }
}

private struct Picture: UIViewRepresentable {
    let view: LivePicture
    let name: String
    let isOpen: Bool

    func makeUIView(context: Context) -> LivePicture { view }

    func updateUIView(_ view: LivePicture, context: Context) {
        view.accessibilityLabel = name
        view.isUserInteractionEnabled = isOpen
    }
}

private struct LiveBar: View {
    let its: OnScreen?
    let hasPicture: Bool
    let isTyping: Bool
    let isPointing: Bool
    let does: (Input) -> Void
    let presses: (OnScreen.Button, OnScreen.Choice?) -> Void
    let types: (Bool) -> Void
    let points: (Bool) -> Void
    let takesPicture: () -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                if let address = its?.address {
                    buttons
                    AddressField(address: address, does: does).frame(minWidth: 120, idealWidth: 120, maxWidth: .infinity).padding(.horizontal, 4)
                } else {
                    Spacer(minLength: 0)
                    buttons
                }
                ours
            }
            VStack(spacing: 4) {
                HStack(spacing: 0) {
                    ScrollView(.horizontal) { buttons }.scrollIndicators(.hidden)
                    ours
                }
                if let address = its?.address { AddressField(address: address, does: does) }
            }
        }
        .frame(minHeight: Size.row)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }

    private var buttons: some View {
        HStack(spacing: 0) {
            ForEach(its?.buttons ?? []) { LiveButton(button: $0, presses: presses) }
        }
    }

    @ViewBuilder
    private var ours: some View {
        if let its, its.looks != true {
            IconButton(icon: "keyboard", name: isTyping ? "Hide the keyboard" : "Type", isOn: isTyping) { types(!isTyping) }
        }
        if its?.points == true {
            IconButton(
                icon: "square-dashed-mouse-pointer", name: isPointing ? "Stop pointing" : "Point at something",
                isOn: isPointing
            ) { points(!isPointing) }
        }
        if hasPicture {
            IconButton(icon: "camera", name: "Add a picture to your message", action: takesPicture)
        }
    }
}

private struct LiveButton: View {
    let button: OnScreen.Button
    let presses: (OnScreen.Button, OnScreen.Choice?) -> Void
    @Environment(\.look) private var look

    private var icon: String { UIImage(named: button.icon) == nil ? "circle" : button.icon }

    var body: some View {
        if let choices = button.choices, !choices.isEmpty {
            Menu {
                ForEach(choices) { choice in
                    SwiftUI.Button(choice.name) { presses(button, choice) }
                }
            } label: {
                Icon(name: icon, size: Size.iconAlone)
                    .foregroundStyle(look.quiet)
                    .frame(width: Size.row, height: Size.row)
                    .contentShape(Rectangle())
            }
            .menuIndicator(.hidden)
            .menuStyle(.button)
            .buttonStyle(.plain)
            .accessibilityLabel(button.name)
            .named(button.name)
        } else {
            IconButton(icon: icon, name: button.name, isOn: button.on == true) { presses(button, nil) }
        }
    }
}

private struct AddressField: View {
    let address: String
    let does: (Input) -> Void
    @State private var typed = ""
    @Environment(\.look) private var look

    var body: some View {
        TextField("Address", text: $typed, prompt: Text("Open a port or a URL").foregroundStyle(look.quiet))
            .font(.control)
            .foregroundStyle(look.text)
            .keyboardType(.URL)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(.go)
            .onSubmit { does(["do": "go", "to": typed]) }
            .padding(.horizontal, 12)
            .frame(height: Size.row)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
            .onChange(of: address, initial: true) { typed = address }
            .named("Address")
    }
}
