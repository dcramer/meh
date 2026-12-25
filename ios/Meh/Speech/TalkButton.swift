import SwiftUI

struct TalkButton: View {
    static let row = "bottom row"
    private static let slack: CGFloat = 12

    let draft: String
    let isOff: Bool
    let canSend: Bool
    @Binding var isOverX: Bool
    @Binding var asksForSpeech: Bool
    let send: () -> Void
    @GestureState private var isTouched = false
    @State private var pressed: Date?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.talkSize) private var talkSize

    private var speech: Speech { gateway.speech }
    private var talk: Speech.Talk? { speech.talk.flatMap { $0.draft == draft ? $0 : nil } }

    var body: some View {
        ZStack(alignment: .trailing) {
            Capsule()
                .fill(talk == nil ? look.raise2 : look.raise)
                .overlay { inside.allowsHitTesting(false) }
                .contentShape(Capsule())
                .opacity(pressed != nil && talk == nil ? 0.7 : 1)
                .gesture(hold)
                .accessibilityElement()
                .accessibilityLabel(name)
                .accessibilityValue(speech.progress.map { "Downloading, \($0)%" } ?? "")
                .accessibilityHint(talk == nil ? "Hold it to send when you let go" : "")
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(.default, tap)
                .named(name)
            if talk != nil {
                SendButton(isWithin: true, isOff: isOff) { speech.send(draft, send) }
                    .padding(.trailing, talkSize.around)
                    .transition(.opacity)
            }
        }
        .frame(height: talkSize.height)
        .onChange(of: isTouched) {
            if !isTouched { Task { loseTouch() } }
        }
        .onChange(of: draft) { loseTouch() }
        .onDisappear { isOverX = false }
    }

    @ViewBuilder
    private var inside: some View {
        if let talk {
            Group {
                if talk.isOver { Spinner() } else { Meter(levels: speech.levels) }
            }
            .padding(.horizontal, talkSize.height)
        } else {
            HStack(spacing: 9) {
                Icon(name: "mic", size: Size.iconAlone).overlay { ring }
                Text("Talk").font(talkSize.lettering)
            }
            .foregroundStyle(look.text)
        }
    }

    @ViewBuilder
    private var ring: some View {
        if let progress = speech.progress {
            Ring(percent: progress, size: 32, colour: look.quiet)
        }
    }

    private var hold: some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(Self.row))
            .updating($isTouched) { _, isTouched, _ in isTouched = true }
            .onChanged { touch in
                if pressed == nil {
                    pressed = touch.time
                    speech.press(in: draft)
                }
                isOverX = isX(touch.location)
            }
            .onEnded { touch in letGo(at: touch) }
    }

    private func isX(_ point: CGPoint) -> Bool {
        talk != nil && CGRect(x: 0, y: 0, width: talkSize.height, height: talkSize.height)
            .insetBy(dx: -Self.slack, dy: -Self.slack).contains(point)
    }

    private func letGo(at touch: DragGesture.Value) {
        guard let since = pressed else { return }
        (pressed, isOverX) = (nil, false)
        if isX(touch.location) {
            speech.throwAway()
        } else if speech.model != .here {
            asksForSpeech = true
        } else {
            speech.letGo(after: touch.time.timeIntervalSince(since), canSend ? send : nil)
        }
    }

    private func loseTouch() {
        guard pressed != nil else { return }
        (pressed, isOverX) = (nil, false)
        speech.losesTouch()
    }

    private func tap() {
        if speech.model == .here { speech.tap(in: draft) } else { asksForSpeech = true }
    }

    private var name: String {
        guard let talk else { return "Talk" }
        return talk.isOver ? "Writing it down" : "Stop listening"
    }
}

extension View {
    func offersSpeech(_ isAsking: Binding<Bool>) -> some View { modifier(OffersSpeech(isAsking: isAsking)) }
}

private struct OffersSpeech: ViewModifier {
    @Binding var isAsking: Bool
    @Environment(Gateway.self) private var gateway

    private var speech: Speech { gateway.speech }

    func body(content: Content) -> some View {
        content
            .confirmationDialog(title, isPresented: $isAsking, titleVisibility: .visible) {
                choices
            } message: {
                Text(about)
            }
            .onChange(of: speech.model) {
                if speech.model == .here { isAsking = false }
            }
    }

    private var title: String {
        switch speech.model {
        case .off, .here: "Talk instead of typing"
        case .waits: "Speech to text waits for Wi-Fi"
        case .getting(let percent): "Downloading speech to text, \(percent)%"
        case .failed: "Couldn't download speech to text"
        }
    }

    private var about: String {
        switch speech.model {
        case .off, .here:
            speech.size.map {
                "meh downloads a model, \($0), and runs it on this \(Platform.device). Your voice never leaves it."
            } ?? "iOS downloads Apple's model once and runs it on this \(Platform.device). Your voice never leaves it."
        case .waits: speech.size.map { "It's \($0)." } ?? ""
        case .getting: "It goes on while meh is open."
        case .failed(let why): why
        }
    }

    @ViewBuilder
    private var choices: some View {
        switch speech.model {
        case .off, .here:
            if speech.networkCosts {
                Button("Download now") { speech.download(anyway: true) }
                Button("Wait for Wi-Fi") { speech.download() }
            } else {
                Button("Download") { speech.download() }
            }
        case .waits:
            Button("Download now") { speech.download(anyway: true) }
            Button("Don't download", role: .destructive, action: speech.dontGet)
        case .getting: Button("Stop downloading", role: .destructive, action: speech.dontGet)
        case .failed: Button("Try again") { speech.download() }
        }
    }
}

private struct Meter: View {
    let levels: [Double]
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 3) {
            ForEach(levels.indices, id: \.self) { nth in
                Capsule().fill(look.text).frame(width: 3, height: 4 + 22 * levels[nth])
            }
        }
        .follows(levels, Motion.quick)
    }
}

struct Spinner: View {
    @State private var isTurned = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Icon(name: "loader-circle", size: Size.iconAlone)
            .foregroundStyle(look.quiet)
            .rotationEffect(.degrees(isTurned ? 360 : 0))
            .animation(.linear(duration: 1.6).repeatForever(autoreverses: false), value: isTurned)
            .onAppear { isTurned = !reduceMotion && !Motion.still }
    }
}
