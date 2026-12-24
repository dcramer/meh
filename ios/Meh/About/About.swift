import MehPhone
import SwiftUI

struct About: Decodable, Sendable {
    let changelog: URL
    let license: String

    static let its: About? = ask(["for": "about"])

    static func ask<Answer: Decodable>(_ asked: [String: Any]) -> Answer? {
        guard let data = try? JSONSerialization.data(withJSONObject: asked),
            let json = String(data: data, encoding: .utf8)
        else { return nil }
        var answer = ""
        withUnsafeMutablePointer(to: &answer) { pointer in
            meh_phone_credits(
                json,
                { context, said in
                    guard let context, let said else { return }
                    context.assumingMemoryBound(to: String.self).pointee = String(cString: said)
                }, pointer)
        }
        guard !answer.isEmpty else { return nil }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try? decoder.decode(Answer.self, from: Data(answer.utf8))
    }
}

struct AboutScreen: View {
    let back: () -> Void
    let openCredits: () -> Void
    @Environment(\.column) private var column
    @Environment(\.openURL) private var openURL
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var version: String {
        let short = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
        if let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String, !build.isEmpty {
            return "\(short) (\(build))"
        }
        return short
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "About meh", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    VStack(spacing: 2) {
                        FactRow(label: "Version", value: version)
                        FactRow(label: "Gateway", value: gateway.gatewayName ?? "Not paired")
                        FactRow(label: "License", value: About.its?.license ?? "")
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    VStack(spacing: 2) {
                        HubRow(icon: "globe", title: "Changelog", value: "GitHub") {
                            if let changelog = About.its?.changelog { openURL(changelog) }
                        }
                        HubRow(icon: "file", title: "Credits", action: openCredits)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    Panel {
                        Text("The app keeps its device key, your gateway address, drafts, unsent messages, and cached copies of recent threads. Full conversations stay on your workers.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                }
                .padding(.horizontal, column.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
    }
}

extension View {
    @ViewBuilder
    func exactLineHeight(_ points: CGFloat, font: UIFont? = nil) -> some View {
        if #available(iOS 26.0, *) {
            lineHeight(.exact(points: points))
        } else if let font {
            lineSpacing(max(0, points - font.lineHeight))
        } else {
            frame(minHeight: points)
        }
    }
}
