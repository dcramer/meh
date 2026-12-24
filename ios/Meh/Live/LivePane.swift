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
    let lacks: String?

    var ref: ScreenRef { ScreenRef(by: by, id: id) }
}

struct OpenScreens: Decodable, Sendable {
    let thread: String
    let open: [OnScreen]
}

@MainActor
@Observable
private final class Live {
    @ObservationIgnored let picture = LivePicture()
    private(set) var small: Still?
    private(set) var isTyping = false
    private(set) var takesVideo = true

    init() {
        picture.keys.turned = { [weak self] in self?.isTyping = $0 }
    }

    func follow(_ stills: Stills) async {
        do {
            for try await still in stills {
                picture.show(still)
                small = still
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
private let besideThePicture: CGFloat = 6

struct LivePane<Buttons: View>: View {
    let thread: String
    let screen: ScreenRef
    let name: String
    let showMessage: () -> Void
    let back: () -> Void
    @ViewBuilder let buttons: Buttons

    @State private var live = Live()
    @State private var last: OnScreen?
    @State private var isSlow = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.scenePhase) private var phase
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Watch: Hashable {
        let isSeen: Bool
        let takesVideo: Bool
    }

    private var its: OnScreen? { gateway.screens(of: thread)?.first { $0.ref == screen } }
    private var isClosed: Bool { gateway.screens(of: thread) != nil && its == nil }
    private var title: String { (its ?? last)?.title ?? name }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader(title: title, subtitle: isClosed ? "Closed" : its?.about, back: back) { buttons }
            LiveBar(its: its, above: live.picture.glass.above, does: does, presses: press)
            Picture(view: live.picture, name: title, isOpen: !isClosed, tones: Tones(look))
                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                .overlay {
                    if isSlow, live.small == nil, !isClosed { ProgressView("Starting").font(.control) }
                }
                .overlay(alignment: .bottom) {
                    if let line = live.picture.glass.note { Note(line: line, picture: live.picture, sends: send) }
                }
                .padding(.horizontal, besideThePicture)
            if live.picture.glass.note == nil {
                Dock(
                    picture: live.picture, small: live.small, isTyping: live.isTyping,
                    types: live.types, takesPicture: takePicture)
            } else {
                Color.clear.frame(height: besideThePicture)
            }
        }
        .onAppear {
            gateway.livePicture = live.picture
            live.picture.glass.asks = { [gateway, unowned picture = live.picture] does in
                gateway.livePicture === picture ? gateway.glass(does) : nil
            }
            live.picture.opens([
                "thread": thread, "by": screen.by, "id": screen.id, "is_calm": reduceMotion || Motion.still,
            ])
        }
        .onDisappear {
            live.picture.stops()
            if gateway.livePicture === live.picture { gateway.livePicture = nil }
        }
        .background(look.ink)
        .task {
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
        }
        .onChange(of: gateway.attached[thread, default: []].count) { before, now in
            if now > before { showMessage() }
        }
    }

    private var does: (Input) -> Void {
        { [gateway, thread, screen] input in
            gateway.tell(["ask": "use_screen", "thread": thread, "screen": screen.said, "inputs": [input]])
        }
    }

    private func send(_ note: String) async {
        do {
            try await gateway.ask(["ask": "send_note", "thread": thread, "text": note])
        } catch {
            gateway.trouble = error.localizedDescription
        }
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
    let tones: Tones

    func makeUIView(context: Context) -> LivePicture { view }

    func updateUIView(_ view: LivePicture, context: Context) {
        view.accessibilityLabel = name
        view.isOpen = isOpen
        view.look(like: tones)
    }
}

private struct LiveBar: View {
    let its: OnScreen?
    let above: [String]
    let does: (Input) -> Void
    let presses: (OnScreen.Button, OnScreen.Choice?) -> Void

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
            }
            VStack(spacing: 4) {
                ScrollView(.horizontal) { buttons }.scrollIndicators(.hidden)
                if let address = its?.address { AddressField(address: address, does: does) }
            }
        }
        .frame(minHeight: Size.row)
        .padding(.horizontal, besideThePicture)
        .padding(.vertical, besideThePicture)
    }

    private var buttons: some View {
        HStack(spacing: 0) {
            if let lacks = its?.lacks { WhatItLacks(words: lacks) }
            ForEach((its?.buttons ?? []).filter { above.contains($0.id) }) { LiveButton(button: $0, presses: presses) }
        }
    }
}

private struct WhatItLacks: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Menu {
            SwiftUI.Button(words) {}
        } label: {
            Icon(name: "triangle-alert", size: Size.iconAlone)
                .foregroundStyle(look.needsYou)
                .frame(width: Size.row, height: Size.row)
                .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
        .accessibilityLabel(words)
        .named(words)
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
