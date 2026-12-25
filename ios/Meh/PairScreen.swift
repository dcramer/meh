import SwiftUI

struct PairScreen: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @State private var link = ""
    @State private var pairing = false
    @State private var trouble: String?
    @State private var camera: Camera = Camera.isThere ? .allowed : .missing
    @State private var pasting = !Camera.isThere

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("meh")
                    .font(.custom(Face.slab, size: 44, relativeTo: .largeTitle).weight(.heavy))
                    .kerning(-0.03 * 44)
                    .foregroundStyle(look.text)
                    .padding(.top, 40)
                    .accessibilityAddTraits(.isHeader)
                VStack(alignment: .leading, spacing: 8) {
                    Text(heading)
                        .font(.pageTitle)
                        .foregroundStyle(look.text)
                    Text(explanation)
                        .font(.reading)
                        .lineSpacing(4)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if !pasting { viewfinder }
                if let trouble {
                    FailedLine(words: trouble).named("Trouble")
                }
                if pasting {
                    Field(words: "Link", text: $link, prompt: "meh://pair/192.168.1.20:7433/#K7Q4M2")
                    MainButton(words: pairing ? "Pairing" : "Pair", busy: pairing) { pair(link) }
                        .disabled(link.trimmingCharacters(in: .whitespaces).isEmpty || pairing)
                }
                if camera != .missing {
                    QuietButton(words: pasting ? "Scan the code instead" : "Paste a link instead") {
                        pasting.toggle()
                        trouble = nil
                    }
                }
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Icon(name: "lock")
                        .foregroundStyle(look.quiet)
                        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                    Text("Whoever opens meh on this \(Platform.device) can then run things on your devices.")
                        .font(.control)
                        .foregroundStyle(look.text)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(.horizontal, 24)
            .padding(.bottom, 24)
            .frame(maxWidth: Layout.narrow)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(look.ink.ignoresSafeArea())
        .task {
            if let asked = UserDefaults.standard.string(forKey: "MehPair"), link.isEmpty {
                link = asked
                pair(asked)
            } else if let invited = gateway.invited {
                pair(invited)
            } else if camera == .allowed {
                camera = await Camera.ask()
            }
        }
        .onChange(of: gateway.invited) { _, invited in
            if let invited { pair(invited) }
        }
    }

    @ViewBuilder
    private var viewfinder: some View {
        switch camera {
        case .allowed:
            ZStack {
                Scanner { scanned in
                    if !pairing, scanned.contains("#") { pair(scanned) }
                }
                if pairing {
                    look.deep.opacity(0.7)
                    Text("Pairing")
                        .font(.sans(Size.body, .semibold))
                        .foregroundStyle(look.text)
                }
            }
            .aspectRatio(1, contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: Rounded.control))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(pairing ? "Pairing" : "Camera, looking for the code")
            .named("Camera")
        case .refused:
            VStack(alignment: .leading, spacing: 10) {
                Text("meh can't use the camera. Allow it in Settings, or paste the link instead.")
                    .font(.control)
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
                PlainButton(words: "Open Settings") {
                    if let settings = URL(string: UIApplication.openSettingsURLString) {
                        UIApplication.shared.open(settings)
                    }
                }
            }
        case .missing:
            EmptyView()
        }
    }

    private var heading: String {
        if case .removed = gateway.standing { return "Pair it again" }
        return "Pair this \(Platform.device)"
    }

    private var explanation: String {
        let how = pasting
            ? "On your computer, open Settings, then Devices, then Add device. Choose iPhone or iPad, copy the link and paste it here."
            : "On your computer, open Settings, then Devices, then Add device, and choose iPhone or iPad. Point the camera at the code it shows."
        if case .removed(let why) = gateway.standing { return "\(why). \(how)" }
        return how
    }

    private func pair(_ asked: String) {
        guard !pairing else { return }
        let trimmed = asked.trimmingCharacters(in: .whitespacesAndNewlines)
        if let url = URL(string: trimmed), url.scheme == "meh", url.host() == "demo" {
            trouble = nil
            gateway.heard(link: url)
            return
        }
        gateway.invited = nil
        pairing = true
        trouble = nil
        Task {
            do {
                try await gateway.ask([
                    "ask": "pair", "link": trimmed,
                    "code": "", "name": Platform.deviceName, "model": Platform.model,
                ])
            } catch {
                trouble = error.localizedDescription
            }
            pairing = false
        }
    }
}

struct QuietButton: View {
    let words: String
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Text(words)
                .font(.control)
                .foregroundStyle(look.quiet)
                .frame(minHeight: 44)
        }
        .buttonStyle(.plain)
        .named(words)
    }
}

struct Field: View {
    let words: String
    @Binding var text: String
    let prompt: String
    @FocusState private var isTypedIn: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(words)
                .font(.sans(Size.note, .semibold))
                .foregroundStyle(look.quiet)
            TextField(words, text: $text, prompt: Text(prompt).foregroundStyle(look.quiet))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .frame(height: Size.row)
                .background(isTypedIn && look.isDark ? look.raise3 : look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                .focused($isTypedIn)
                .named(words)
        }
    }
}

struct MainButton: View {
    let words: String
    var busy = false
    let action: () -> Void
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Button(action: action) {
            Text(words)
                .font(.sans(Size.control, .semibold))
                .foregroundStyle(isEnabled || busy ? look.ink : look.faint)
                .frame(maxWidth: .infinity, minHeight: Size.row)
                .background(isEnabled || busy ? look.text : look.raise3, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .buttonStyle(Press())
        .named(words)
    }
}

struct PlainButton: View {
    let words: String
    var name: String?
    var isMain = false
    var isWide = false
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Text(words)
                .lineLimit(1)
                .font(.sans(Size.control, isWide && isMain ? .semibold : .regular))
                .foregroundStyle(isMain ? look.ink : look.text)
                .padding(.horizontal, 14)
                .frame(maxWidth: isWide ? .infinity : nil, minHeight: Size.row)
                .background(isMain ? look.text : look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .buttonStyle(Press(whenOff: 0.5))
        .named(name ?? words)
    }
}
