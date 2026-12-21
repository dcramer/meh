import SwiftUI

struct SignInRow: View {
    static let height: CGFloat = 56

    let row: WantedSignIn
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Icon(name: row.icon).foregroundStyle(look.text)
            Text(row.name)
                .font(.sans(Size.control, .semibold))
                .foregroundStyle(look.text)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            if row.inBrowser { ProgressView().controlSize(.small) }
            PlainButton(words: "Sign in", name: row.says) { gateway.signIn(row.to) }
                .accessibilityLabel(row.says)
        }
        .frame(minHeight: Self.height)
        .swipeActions(edge: .trailing) { notNow.tint(look.underWhite) }
        .contextMenu { notNow }
        .modifier(InList())
    }

    private var notNow: some View {
        Button("Not now") { gateway.putOffSignIn(row.to) }
    }
}

struct SignInsSheet: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.dismiss) private var dismiss

    private var rows: [WantedSignIn] { gateway.signIns?.rows ?? [] }

    var body: some View {
        List {
            ForEach(rows) { SignInRow(row: $0) }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .padding(.top, 20)
        .background(look.ink.ignoresSafeArea())
        .presentationDetents([.height(CGFloat(rows.count) * SignInRow.height + 36), .large])
        .presentationDragIndicator(.visible)
        .onChange(of: rows.isEmpty) { if rows.isEmpty { dismiss() } }
    }
}
