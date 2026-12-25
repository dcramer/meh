import SwiftUI

struct EngineRow: View {
    let engine: Speech.Listed
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var speech: Speech { gateway.speech }

    var body: some View {
        if let fetch = engine.fetch {
            Panel {
                BesideOrBelow(spacing: 8, isApart: false) {
                    words(isFailed: fetch == .failed).accessibilityElement(children: .combine).named(engine.name)
                } second: {
                    HStack(spacing: 8) {
                        controls(fetch)
                        IconButton(icon: "x", name: "Don't download \(engine.name)", action: speech.dontGet)
                            .padding(.trailing, -IconButton.around)
                    }
                    .padding(.vertical, -2)
                }
            }
        } else {
            Button {
                speech.pick(engine.id)
            } label: {
                Panel(isChosen: engine.isUsed) {
                    HStack(spacing: 12) {
                        BesideOrBelow(spacing: 12, isApart: false) {
                            words(isFailed: false)
                        } second: {
                            if !engine.isUsed, let size = engine.size {
                                Text(size).font(.control).foregroundStyle(look.quiet).lineLimit(1).fixedSize()
                            }
                        }
                        if engine.isUsed { Icon(name: "check").foregroundStyle(look.text) }
                    }
                }
            }
            .buttonStyle(Press())
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(engine.isUsed ? .isSelected : [])
            .named(engine.name)
        }
    }

    private func words(isFailed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(engine.name).font(.sans(Size.control, .semibold)).foregroundStyle(look.text)
            Text(engine.line).font(.control).foregroundStyle(isFailed ? look.failed : look.quiet)
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func controls(_ fetch: Speech.Listed.Fetch) -> some View {
        switch fetch {
        case .waits: PlainButton(words: "Download now") { speech.pick(engine.id, anyway: true) }
        case .getting(let percent): Ring(percent: percent, size: 24, colour: look.text, track: look.line)
        case .preparing: Spinner()
        case .failed: PlainButton(words: "Try again") { speech.pick(engine.id) }
        }
    }
}
