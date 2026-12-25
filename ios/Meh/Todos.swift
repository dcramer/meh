import SwiftUI

struct TodoRow: View {
    private static let height: CGFloat = 52

    let row: Todo
    let isFirst: Bool
    let isLast: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var proof: [Proof] { row.proof ?? [] }

    private var ground: UnevenRoundedRectangle {
        let (top, bottom) = (isFirst ? Rounded.card : 0, isLast && proof.isEmpty ? Rounded.card : 0)
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top)
    }

    var body: some View {
        its
        if !proof.isEmpty {
            let bottom = isLast ? Rounded.card : 0
            ProofRows(
                proof: proof, hasMore: false,
                shape: UnevenRoundedRectangle(bottomLeadingRadius: bottom, bottomTrailingRadius: bottom)
            )
            .padding(.top, 2)
            .modifier(InList())
        }
    }

    private var its: some View {
        HStack(spacing: 10) {
            Icon(name: row.icon).foregroundStyle(row.isWarning ? look.failed : look.quiet)
            BesideOrBelow(spacing: 10, isApart: false) {
                Text(row.words)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimitIfUsual(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } second: {
                if row.inBrowser {
                    ProgressView().controlSize(.small)
                    PlainButton(words: "Cancel") { gateway.stopSignIn() }
                } else if let to = row.signIn {
                    PlainButton(words: "Sign in", name: "Sign in, \(row.words)") { gateway.signIn(to) }
                        .accessibilityLabel("Sign in, \(row.words)")
                } else {
                    Text("On desktop").font(.note).foregroundStyle(look.quiet)
                }
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, row.signIn == nil ? 12 : 4)
        .padding(.vertical, 4)
        .holdsText(Self.height)
        .background(look.raise, in: ground)
        .contentShape(.contextMenuPreview, ground)
        .swipeActions(edge: .trailing) { if row.canWait { notNow.tint(look.underWhite) } }
        .contextMenu { if row.canWait { notNow } }
        .modifier(InList())
    }

    private var notNow: some View {
        Button("Not now") { gateway.putOff(row.key) }
    }
}
