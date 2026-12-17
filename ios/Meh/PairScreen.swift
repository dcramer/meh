import SwiftUI

struct PairScreen: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @State private var link = ""
    @State private var code = ""
    @State private var pairing = false
    @State private var trouble: String?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("meh")
                    .font(.custom(Face.slab, fixedSize: 44).weight(.heavy))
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
                VStack(spacing: 10) {
                    Field(words: "Link", text: $link, prompt: "https://192.168.1.20:7433/#K7Q4M2")
                    Field(words: "Code", text: $code, prompt: "K7Q4M2, if the link hasn't got it")
                }
                if let trouble {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        MarkView(mark: .failed)
                        Text(trouble)
                            .font(.control)
                            .foregroundStyle(look.text)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .named("Trouble")
                }
                MainButton(words: pairing ? "Pairing" : "Pair", busy: pairing) { pair() }
                    .disabled(link.trimmingCharacters(in: .whitespaces).isEmpty || pairing)
                Text("The code works once, for 10 minutes. It's never sent: both sides prove they know it.")
                    .font(.note)
                    .foregroundStyle(look.faint)
                    .fixedSize(horizontal: false, vertical: true)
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
                pair()
            }
        }
    }

    private var heading: String {
        if case .removed = gateway.standing { return "Pair it again" }
        return "Pair this phone"
    }

    private var explanation: String {
        if case .removed(let why) = gateway.standing {
            return "\(why). On your computer, open Settings, then Devices, then Add device, and paste the link here."
        }
        return "On your computer, open Settings, then Devices, then Add device. Paste the link it shows here."
    }

    private func pair() {
        pairing = true
        trouble = nil
        Task {
            do {
                try await gateway.ask([
                    "ask": "pair", "link": link.trimmingCharacters(in: .whitespacesAndNewlines),
                    "code": code.trimmingCharacters(in: .whitespacesAndNewlines), "name": Platform.deviceName,
                ])
            } catch {
                trouble = error.localizedDescription
            }
            pairing = false
        }
    }
}

struct Field: View {
    let words: String
    @Binding var text: String
    let prompt: String
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(words)
                .font(.sans(Size.note, .semibold))
                .foregroundStyle(look.quiet)
            TextField(words, text: $text, prompt: Text(prompt).foregroundStyle(look.faint))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .frame(height: Size.row)
                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                .overlay(RoundedRectangle(cornerRadius: Rounded.control).stroke(look.line))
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
                .font(.sans(Size.body, .semibold))
                .foregroundStyle(look.ink)
                .frame(maxWidth: .infinity, minHeight: Size.row)
                .background(isEnabled || busy ? look.text : look.bar, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .buttonStyle(.plain)
        .named(words)
    }
}

struct PlainButton: View {
    let words: String
    var tint: Color?
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Text(words)
                .font(.control)
                .foregroundStyle(tint ?? look.text)
                .padding(.horizontal, 14)
                .frame(minHeight: Size.row)
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .buttonStyle(.plain)
        .named(words)
    }
}
