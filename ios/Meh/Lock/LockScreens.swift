import SwiftUI

struct LockOffer: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var lock: Lock { gateway.lock }
    private var isPasscode: Bool { lock.way == .passcode }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Spacer()
            Icon(name: "lock", size: 36)
                .foregroundStyle(look.text)
                .padding(.bottom, 12)
            Text(isPasscode ? "Lock meh with your passcode" : "Lock meh with \(lock.name)")
                .font(.pageTitle)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            Text("meh can run things on your devices. This keeps out anyone else who's holding your \(Platform.device).")
                .font(.reading)
                .lineSpacing(4)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            if let trouble = gateway.trouble { FailedLine(words: trouble) }
            Spacer()
            MainButton(words: "Use \(lock.name)", busy: lock.isChecking) { Task { await lock.choose(true) } }
            QuietButton(words: "Not now") { Task { await lock.decline() } }
                .frame(maxWidth: .infinity)
        }
        .padding(.horizontal, 24)
        .padding(.bottom, 12)
        .frame(maxWidth: Layout.narrow)
        .frame(maxWidth: .infinity)
        .background(look.ink.ignoresSafeArea())
    }
}

struct LockedScreen: View {
    let lock: Lock
    let look: Look
    let scale: TextScale

    var body: some View {
        VStack {
            Spacer()
            Icon(name: "meh-face", size: 72)
                .foregroundStyle(look.text)
            Spacer()
            MainButton(words: "Unlock", busy: lock.isChecking) { Task { await lock.open() } }
        }
        .padding(.horizontal, 24)
        .padding(.bottom, 24)
        .frame(maxWidth: Layout.narrow)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(look.ink.ignoresSafeArea())
        .environment(\.look, look)
        .environment(\.textScale, scale)
    }
}

struct LockRow: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var lock: Lock { gateway.lock }
    private var words: String { "Lock with \(lock.name)" }

    var body: some View {
        Button {
            Task { await lock.choose(!lock.isOn) }
        } label: {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: "lock")
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    Text(words)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                    Spacer(minLength: 8)
                    Switch(isOn: lock.isOn)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(words)
        .accessibilityValue(lock.isOn ? "On" : "Off")
        .accessibilityAddTraits([.isButton, .isToggle])
        .named("Lock")
    }
}
