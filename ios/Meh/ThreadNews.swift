import SwiftUI

struct Saving: Decodable, Identifiable, Equatable, Sendable {
    let id: UInt64
    let name: String
    let words: String
    let part: Double
}

struct SavingsHeard: Decodable, Sendable {
    let savings: [Saving]
}

struct ThreadNews: View {
    @Environment(Gateway.self) private var gateway

    var body: some View {
        ForEach(gateway.savings) { saving in
            SavingBar(saving: saving) { gateway.tell(["ask": "stop_saving", "saving": saving.id]) }
        }
        TroubleNews()
    }
}

struct TroubleNews: View {
    @Environment(Gateway.self) private var gateway

    var body: some View {
        if let trouble = gateway.trouble ?? gateway.speech.trouble {
            TroubleBar(words: trouble) { (gateway.trouble, gateway.speech.trouble) = (nil, nil) }
        }
    }
}

private struct SavingBar: View {
    let saving: Saving
    let stop: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Icon(name: "download").foregroundStyle(look.quiet)
            BesideOrBelow(spacing: 8) {
                Text(saving.name)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
            } second: {
                Text(saving.words)
                    .font(.note)
                    .monospacedDigit()
                    .foregroundStyle(look.quiet)
                    .fixedSize()
            }
            IconButton(icon: "x", name: "Stop saving \(saving.name)", action: stop)
        }
        .padding(.leading, column.bleed)
        .overlay(alignment: .bottomLeading) {
            GeometryReader { space in
                Rectangle().fill(look.quiet).frame(width: space.size.width * min(max(saving.part, 0), 1))
            }
            .frame(height: 3)
        }
        .background(look.raise)
        .clipShape(RoundedRectangle(cornerRadius: Rounded.card))
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .named("Saving")
    }
}

private struct TroubleBar: View {
    let words: String
    let dismiss: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            FailedLine(words: words)
            Spacer(minLength: 0)
            Button("Hide", action: dismiss)
                .font(.control)
                .foregroundStyle(look.quiet)
                .buttonStyle(.plain)
                .named("Hide")
        }
        .padding(column.bleed)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .named("Trouble")
    }
}
