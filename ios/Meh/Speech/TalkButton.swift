import SwiftUI

struct TalkButton: View {
    let draft: String
    @Binding var selection: TextSelection?
    let focus: () -> Void
    @GestureState private var isTouched = false
    @State private var pressed: Date?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var speech: Speech { gateway.speech }
    private var talk: Speech.Talk? { speech.talk.flatMap { $0.draft == draft ? $0 : nil } }

    var body: some View {
        HStack(spacing: 0) {
            if let talk, !talk.isOver {
                IconButton(icon: "x", name: "Throw away", action: speech.throwAway)
            }
            if speech.model == .here || talk != nil { button } else { GetSpeechButton() }
        }
        .onChange(of: draft) { left, _ in speech.leave(left) }
        .onChange(of: speech.cursor) { putCursor() }
        .onDisappear { speech.leave(draft) }
    }

    private var button: some View {
        ZStack {
            if let talk {
                if talk.isOver { Spinner() } else { Meter(levels: speech.levels) }
            } else {
                Icon(name: "mic").foregroundStyle(look.quiet)
            }
        }
        .frame(width: 32, height: 32)
        .background(
            talk == nil ? .clear : look.raise3, in: RoundedRectangle(cornerRadius: Rounded.control)
        )
        .frame(width: Size.row, height: Size.row)
        .contentShape(Rectangle())
        .opacity(pressed != nil && talk == nil ? 0.7 : 1)
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($isTouched) { _, isTouched, _ in isTouched = true }
                .onChanged { touch in press(at: touch.time) }
                .onEnded { touch in letGo(at: touch.time) }
        )
        .onChange(of: isTouched) {
            if !isTouched { Task { letGo(at: .now) } }
        }
        .accessibilityElement()
        .accessibilityLabel(name)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction {
            speech.press(in: draft)
            speech.letGo(after: 0)
            focus()
        }
        .named(name)
    }

    private func putCursor() {
        let text = gateway.drafts[draft, default: ""]
        guard let cursor = speech.cursor, cursor.draft == draft,
            let at = text.utf8.index(text.startIndex, offsetBy: cursor.at, limitedBy: text.endIndex)
        else { return }
        selection = TextSelection(insertionPoint: at)
    }

    private func press(at time: Date) {
        guard pressed == nil else { return }
        pressed = time
        speech.press(in: draft)
        focus()
    }

    private func letGo(at time: Date) {
        guard let since = pressed else { return }
        pressed = nil
        speech.letGo(after: time.timeIntervalSince(since))
    }

    private var name: String {
        guard let talk else { return "Hold to talk" }
        return talk.isOver ? "Writing it down" : "Stop listening"
    }
}

private struct GetSpeechButton: View {
    @State private var isAsking = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var speech: Speech { gateway.speech }

    var body: some View {
        Button {
            isAsking = true
        } label: {
            mark.frame(width: Size.row, height: Size.row).contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel("Speech to text")
        .accessibilityValue(progress.map { "Downloading, \($0)%" } ?? "")
        .named("Set up speech to text")
        .confirmationDialog(title, isPresented: $isAsking, titleVisibility: .visible) {
            choices
        } message: {
            Text(about)
        }
        .onChange(of: speech.model) {
            if speech.model == .here { isAsking = false }
        }
    }

    private var mark: some View {
        ZStack {
            if let progress {
                Circle().stroke(look.line, lineWidth: 2)
                Circle()
                    .trim(from: 0, to: Double(progress) / 100)
                    .stroke(look.text, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                    .animation(Motion.usual, value: progress)
            }
            Icon(name: "mic", size: progress == nil ? 16 : 11)
                .foregroundStyle(speech.model == .waits ? look.faint : look.quiet)
        }
        .frame(width: 24, height: 24)
    }

    private var progress: Int? {
        if case .getting(let percent) = speech.model { percent } else { nil }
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
        HStack(spacing: 2) {
            ForEach(levels.indices, id: \.self) { nth in
                Capsule().fill(look.text).frame(width: 2, height: 3 + 11 * levels[nth])
            }
        }
        .animation(Motion.quick, value: levels)
    }
}

private struct Spinner: View {
    @State private var isTurned = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Icon(name: "loader-circle", size: 13)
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
            "Hold the microphone to talk. The model is part of iOS."
        case .off, .failed: "Runs on this \(Platform.device). \(speech.size)."
        case .waits: "Waits for Wi-Fi."
        case .getting(let percent): "Downloading, \(percent)%"
        case .here: "Hold the microphone to talk. \(speech.size)."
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
