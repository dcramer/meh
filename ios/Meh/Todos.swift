import SwiftUI

struct TodoRow: View {
    private static let height: CGFloat = 52

    let row: Todo
    let isFirst: Bool
    let isLast: Bool
    @State private var confirmRemove: DeviceAction?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var proof: [Proof] { row.proof ?? [] }
    private var actions: [DeviceAction] { row.actions ?? [] }

    private var ground: UnevenRoundedRectangle {
        let (top, bottom) = (isFirst ? Rounded.card : 0, isLast && proof.isEmpty ? Rounded.card : 0)
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top)
    }

    var body: some View {
        its
            .alert("Remove this device?", isPresented: Binding(
                get: { confirmRemove != nil },
                set: { if !$0 { confirmRemove = nil } }
            )) {
                Button("Remove", role: .destructive) {
                    if let action = confirmRemove {
                        gateway.deviceAction(action)
                    }
                    confirmRemove = nil
                }
                Button("Cancel", role: .cancel) { confirmRemove = nil }
            } message: {
                Text("It will disconnect immediately. You can add it again later.")
            }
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
                } else if !actions.isEmpty {
                    HStack(spacing: 8) {
                        ForEach(actions, id: \.self) { action in
                            PlainButton(words: action.label, name: "\(action.label), \(row.words)") {
                                if action.danger == true {
                                    confirmRemove = action
                                } else {
                                    gateway.deviceAction(action)
                                }
                            }
                        }
                    }
                } else if row.openDevices == true {
                    Text("In Devices").font(.note).foregroundStyle(look.quiet)
                } else {
                    Text("On desktop").font(.note).foregroundStyle(look.quiet)
                }
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, row.signIn == nil && actions.isEmpty ? 12 : 4)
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
