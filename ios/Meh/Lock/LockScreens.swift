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
            if let trouble = lock.trouble { FailedLine(words: trouble) }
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
            Icon(name: Icons.meh, size: 72)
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

struct BlockedScreen: View {
    let gateway: Gateway
    let look: Look
    let scale: TextScale

    private var device: String { Platform.device }

    var body: some View {
        Group {
            if gateway.pairingFromBlocked {
                PairScreen {
                    gateway.pairingFromBlocked = false
                    gateway.tell(["ask": "cancel_pair"])
                }
            } else {
                VStack(spacing: 0) {
                    Spacer()
                    Icon(name: Icons.mehAsleep, size: 44)
                        .foregroundStyle(look.text)
                    Text("This \(device) is blocked")
                        .font(.sans(Size.title, .semibold))
                        .foregroundStyle(look.text)
                        .multilineTextAlignment(.center)
                        .padding(.top, 22)
                        .accessibilityAddTraits(.isHeader)
                    VStack(alignment: .leading, spacing: 0) {
                        step("1", Text("Open meh on your computer").foregroundStyle(look.thread))
                        step(
                            "2",
                            Text("Go to ").foregroundStyle(look.thread)
                                + Text("Settings").fontWeight(.semibold).foregroundStyle(look.text)
                                + Text(", then ").foregroundStyle(look.thread)
                                + Text("Devices").fontWeight(.semibold).foregroundStyle(look.text)
                        )
                        step(
                            "3",
                            Text("Choose this \(device), then ").foregroundStyle(look.thread)
                                + Text("Unblock").fontWeight(.semibold).foregroundStyle(look.text)
                        )
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
                    .padding(.top, 22)
                    Spacer()
                    Button {
                        gateway.pairingFromBlocked = true
                    } label: {
                        Text("Pair with another gateway")
                            .font(.sans(Size.body, .medium))
                            .foregroundStyle(look.quiet)
                            .holdsText()
                    }
                    .buttonStyle(Press())
                    .padding(.bottom, 16)
                    .named("Pair with another gateway")
                }
                .padding(.horizontal, 32)
                .frame(maxWidth: Layout.narrow)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(look.ink.ignoresSafeArea())
            }
        }
        .environment(gateway)
        .environment(\.look, look)
        .environment(\.textScale, scale)
        .tint(look.text)
    }

    private func step(_ number: String, _ words: Text) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            Text(number)
                .font(.sans(16, .semibold))
                .foregroundStyle(look.quiet)
                .frame(width: 12, alignment: .leading)
            words
                .font(.sans(16, .regular))
                .lineSpacing(4)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 10)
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
