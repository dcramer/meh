import SwiftUI

struct Composer: View {
    enum Way: String {
        case talking
        case typing
    }

    struct Stop {
        let hasQueue: Bool
        let isOff: Bool
        let act: () -> Void
    }

    static let way = "composes"

    let draft: String
    let prompt: String
    var most: Int?
    let skills: SkillPicker
    let canSend: Bool
    var stop: Stop?
    let send: () -> Void
    @AppStorage(Self.way) private var way = Way.talking
    @State private var isOverX = false
    @State private var asksForSpeech = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.isCovered) private var isCovered
    @Environment(\.look) private var look

    private var speech: Speech { gateway.speech }
    private var words: String { gateway.drafts[draft, default: ""] }
    private var isTalking: Bool { speech.talks(in: draft) }
    private var isTyping: Bool { speech.isOff || way == .typing }
    private var isOff: Bool { !canSend || !gateway.canSend(draft) }

    var body: some View {
        VStack(alignment: .trailing, spacing: 0) {
            if !isTyping, !words.isBlank {
                YourWords(words: words, most: most, correct: correct).padding(.bottom, 14)
            }
            VStack(alignment: .leading, spacing: 8) {
                ReplyRow(draft: draft)
                ArtifactOriginRow(draft: draft)
                AttachedRow(draft: draft)
                HStack(alignment: .bottom, spacing: 8) {
                    left
                    if isTyping {
                        TypeBox(draft: draft, prompt: prompt, most: most, skills: skills) { sendOrStop }
                            .transition(.opacity)
                    } else {
                        TalkButton(
                            draft: draft, isOff: isOff, canSend: canSend, isOverX: $isOverX,
                            asksForSpeech: $asksForSpeech, send: send
                        )
                        .transition(.opacity)
                        if !isTalking { right }
                    }
                }
                .coordinateSpace(.named(TalkButton.row))
            }
            .accessibilityElement(children: .contain)
            .named("Message box")
            .belowSkills(skills)
        }
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .padding(.bottom, bottomLine ?? column.besideGround)
        .follows(isTyping)
        .follows(speech.isOff)
        .follows(isTalking)
        .offersSpeech($asksForSpeech)
        .onChange(of: draft) { left, _ in speech.leave(left) }
        .onChange(of: speech.cursor) { putCursor() }
        .onChange(of: gateway.typesIn == draft && !isCovered, initial: true) { _, types in
            guard types else { return }
            gateway.typesIn = nil
            correct()
        }
        .onDisappear { speech.leave(draft) }
    }

    @ViewBuilder
    private var left: some View {
        if speech.isOff {
            EmptyView()
        } else if isTyping {
            RoundButton(icon: "mic", name: "Talk", action: talk)
        } else if isTalking {
            RoundButton(icon: "x", name: "Throw away", isMain: isOverX, action: speech.throwAway)
        } else {
            RoundButton(icon: "keyboard", name: "Type", action: type)
        }
    }

    @ViewBuilder
    private var right: some View {
        if !gateway.isEmpty(draft) {
            SendButton(isOff: isOff, action: sendAll)
        } else if let stop {
            StopButton(hasQueue: stop.hasQueue, isOff: stop.isOff, action: stop.act)
        }
    }

    @ViewBuilder
    private var sendOrStop: some View {
        if let stop, gateway.isEmpty(draft) {
            StopButton(isWithin: true, hasQueue: stop.hasQueue, isOff: stop.isOff, action: stop.act)
        } else {
            SendButton(isWithin: true, isOff: isOff, action: sendAll)
        }
    }

    private func sendAll() { speech.send(draft, send) }

    private func type() {
        way = .typing
        skills.focus()
    }

    private func correct() {
        speech.keep(draft)
        type()
    }

    private func talk() {
        skills.cancelFocus()
        Keyboard.dismiss()
        way = .talking
        if speech.model == .here { speech.tap(in: draft) } else { asksForSpeech = true }
    }

    private func putCursor() {
        guard let cursor = speech.cursor, cursor.draft == draft else { return }
        skills.putCursor(at: cursor.at, in: words)
    }
}

extension String {
    var isBlank: Bool { allSatisfy(\.isWhitespace) }
}

private struct ArtifactOriginRow: View {
    let draft: String
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if let origin = gateway.artifactOrigin[draft] {
            HStack(spacing: 6) {
                Icon(name: "layout-grid", size: 14).foregroundStyle(look.faint)
                Text("From artifact")
                    .font(.note)
                    .foregroundStyle(look.quiet)
                Text(origin.name)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
                IconButton(icon: "x", name: "Remove artifact attribution") {
                    gateway.clearArtifactOrigin(in: draft)
                }
            }
            .padding(.leading, 10)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
        }
    }
}

private struct ReplyRow: View {
    let draft: String
    @State private var snapshot: UIImage?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if let reply = gateway.replyTo[draft] {
            let isFile = reply.icon != nil
            HStack(spacing: 6) {
                Button {
                    if reply.canJump { gateway.jumpToReply(thread: draft) }
                } label: {
                    HStack(spacing: 6) {
                        Icon(name: "reply", size: 14).foregroundStyle(look.faint)
                        if let snapshot {
                            Image(uiImage: snapshot)
                                .resizable()
                                .scaledToFill()
                                .frame(width: 20, height: 20)
                                .clipShape(RoundedRectangle(cornerRadius: 4))
                                .accessibilityHidden(true)
                        } else if let icon = reply.icon {
                            Icon(name: icon, size: 13).foregroundStyle(look.faint)
                        }
                        Text(reply.title)
                            .font(isFile ? .control : .note)
                            .foregroundStyle(isFile ? look.quiet : look.faint)
                            .lineLimit(1)
                            .fixedSize(horizontal: !isFile, vertical: false)
                        if let detail = reply.detail {
                            Text("· \(detail)")
                                .font(.note)
                                .foregroundStyle(look.faint)
                                .lineLimit(1)
                        }
                        if !reply.snippet.isEmpty {
                            Text(reply.snippet)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(reply.accessibleLabel)
                IconButton(icon: "x", name: "Cancel reply") { gateway.clearReply(in: draft) }
            }
            .padding(.leading, 10)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
            .task(id: reply.snapshotPath) {
                if let path = reply.snapshotPath {
                    snapshot = await Thumbnail.of(path)
                } else {
                    snapshot = nil
                }
            }
        }
    }
}
