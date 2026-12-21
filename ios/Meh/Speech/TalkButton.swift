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
                SendButton(size: Size.row, isOff: isOff) { speech.send(draft, send) }
                    .padding(.trailing, (Size.talk - Size.row) / 2)
                    .transition(.opacity)
            }
        }
        .frame(height: Size.talk)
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
            .padding(.horizontal, Size.talk)
        } else {
            HStack(spacing: 9) {
                Icon(name: "mic", size: 20).overlay { ring }
                Text("Talk").font(.talk)
            }
            .foregroundStyle(look.text)
        }
    }

    @ViewBuilder
    private var ring: some View {
        if let progress = speech.progress {
            Circle()
                .trim(from: 0, to: Double(progress) / 100)
                .stroke(look.quiet, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .frame(width: 32, height: 32)
                .follows(progress)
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
        talk != nil && CGRect(x: 0, y: 0, width: Size.talk, height: Size.talk)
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
            speech.engine == .apple
                ? "iOS downloads Apple's model once and runs it on this \(Platform.device). Your voice never leaves it."
                : "meh downloads a model, \(speech.size), and runs it on this \(Platform.device). Your voice never leaves it."
        case .waits: "It's \(speech.size)."
        case .getting: "It goes on while meh is open."
        case .failed(let why): why
        }
    }

    @ViewBuilder
    private var choices: some View {
        switch speech.model {
        case .off, .here:
            if speech.networkCosts, speech.engine == .nemotron {
                Button("Download now") { speech.download(anyway: true) }
                Button("Wait for Wi-Fi") { speech.download() }
            } else {
                Button("Download") { speech.download() }
            }
        case .waits:
            Button("Download now") { speech.download(anyway: true) }
            Button("Don't download", role: .destructive, action: speech.remove)
        case .getting: Button("Stop downloading", role: .destructive, action: speech.remove)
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

private struct Spinner: View {
    @State private var isTurned = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Icon(name: "loader-circle", size: 20)
            .foregroundStyle(look.quiet)
            .rotationEffect(.degrees(isTurned ? 360 : 0))
            .animation(.linear(duration: 1.6).repeatForever(autoreverses: false), value: isTurned)
            .onAppear { isTurned = !reduceMotion && !Motion.still }
    }
}

struct SpeechRow: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var speech: Speech { gateway.speech }

    var body: some View {
        Panel {
            VStack(alignment: .leading, spacing: 8) {
                now
                if speech.canPick {
                    Segments(
                        choices: [(.apple, "Apple"), (.nemotron, "Nemotron")],
                        chosen: Binding(get: { speech.engine }, set: { speech.pick($0) }))
                }
            }
            .padding(.vertical, speech.canPick ? 8 : 0)
        }
    }

    private var now: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                Text("Speech to text").font(.sans(Size.control, .medium)).foregroundStyle(look.text)
                if case .failed(let why) = speech.model {
                    FailedLine(words: why)
                } else {
                    Text(detail)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            .named("Speech to text")
            Spacer(minLength: 0)
            controls
        }
    }

    private var detail: String {
        switch speech.model {
        case .off where speech.engine == .apple:
            "Runs on this \(Platform.device). iOS downloads the model."
        case .here where speech.engine == .apple:
            "Talk instead of typing. The model is part of iOS."
        case .off, .failed: "Runs on this \(Platform.device). \(speech.size)."
        case .waits: "Waits for Wi-Fi."
        case .getting(let percent): "Downloading, \(percent)%"
        case .here: "Talk instead of typing. \(speech.size)."
        }
    }

    @ViewBuilder
    private var controls: some View {
        switch speech.model {
        case .off: PlainButton(words: "Download", name: "Download speech to text") { speech.download() }
        case .waits:
            PlainButton(words: "Cancel", name: "Cancel speech to text", action: speech.remove)
            PlainButton(words: "Download now") { speech.download(anyway: true) }
        case .getting:
            PlainButton(words: "Cancel", name: "Cancel speech to text", action: speech.remove)
        case .here where speech.engine == .apple: EmptyView()
        case .here: PlainButton(words: "Remove", name: "Remove speech to text", action: speech.remove)
        case .failed:
            PlainButton(words: "Cancel", name: "Cancel speech to text", action: speech.remove)
            PlainButton(words: "Try again") { speech.download() }
        }
    }
}
