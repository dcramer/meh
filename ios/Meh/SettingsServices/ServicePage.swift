import SwiftUI

extension ServiceAction {
    var said: [String: Any] {
        switch self {
        case .signIn: ["type": "sign_in"]
        case .switchAccount: ["type": "switch_account"]
        case .signOut: ["type": "sign_out"]
        case .check: ["type": "check"]
        case .addKey: ["type": "add_key"]
        case .setKey(let name): ["type": "set_key", "name": name]
        }
    }
}

struct ServicePage: Codable, Equatable, Sendable {
    let owner: String
    let access: ServiceAccess?
    let tools: ServiceTools?
}

struct ServiceAccess: Codable, Equatable, Sendable {
    let brief: String
    let all: String?
}

struct ServiceTools: Codable, Equatable, Sendable {
    let count: String
    let canChange: String?
    let about: String?
    let search: Bool
    let kinds: [String]
    let leftOut: String?
    let all: [ServiceTool]
}

struct ServiceTool: Codable, Equatable, Sendable {
    let name: String
    let brief: String
    let tag: String?
    let kind: String?
    let details: ServiceToolDetails?
}

struct ServiceToolDetails: Codable, Equatable, Sendable {
    let says: String
    let about: String
    let takes: [ServiceToolTakes]
    let isShortened: Bool
}

struct ServiceToolTakes: Codable, Equatable, Sendable {
    let name: String
    let `is`: String
    let about: String
    let choices: String
}

private struct LooksAtService: ViewModifier {
    let owner: String?
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        content
            .onAppear { gateway.lookAtService(owner) }
            .onChange(of: owner) { gateway.lookAtService(owner) }
            .onDisappear { gateway.lookAtService(nil) }
    }
}

extension View {
    func looksAtService(_ owner: String?) -> some View {
        modifier(LooksAtService(owner: owner))
    }
}

struct ServiceMenu: View {
    let account: ServiceAccount?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if let account, !account.more.isEmpty {
            Menu {
                ForEach(account.more, id: \.self) { offer in
                    Button(offer.label) { gateway.act(offer.action, on: account.owner) }
                }
            } label: {
                Icon(name: "ellipsis", size: Size.iconAlone)
                    .foregroundStyle(look.quiet)
                    .frame(width: Size.row, height: Size.row)
                    .contentShape(Rectangle())
            }
            .menuIndicator(.hidden)
            .menuStyle(.button)
            .buttonStyle(Press())
            .accessibilityLabel("More")
            .named("More")
        }
    }
}

struct ServiceAccessRow: View {
    let access: ServiceAccess
    @State private var showsAll = false
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            VStack(alignment: .leading, spacing: 6) {
                BesideOrBelow(spacing: 12) {
                    Text("Access")
                        .font(.sans(Size.control, .medium))
                        .foregroundStyle(look.text)
                } second: {
                    if access.all != nil {
                        PlainButton(words: showsAll ? "Show less" : "Show all") { showsAll.toggle() }
                    }
                }
                Text(showsAll ? access.all ?? access.brief : access.brief)
                    .font(.mono(Size.label))
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
        }
    }
}

struct ServiceToolsGroup: View {
    let tools: ServiceTools
    @State private var unfolded: String?
    @State private var showsAll = false
    @Environment(\.look) private var look

    var body: some View {
        RowGroup(title: "Tools") {
            if tools.search {
                Button {
                    showsAll = true
                } label: {
                    Panel {
                        HStack(spacing: 14) {
                            Icon(name: "wrench")
                                .foregroundStyle(look.quiet)
                                .frame(width: 24)
                            NameAndDetail(name: tools.count, detail: tools.canChange ?? "")
                            Icon(name: "chevron-right", size: 14)
                                .foregroundStyle(look.quiet)
                        }
                    }
                }
                .buttonStyle(Press())
                .accessibilityElement(children: .combine)
                .named("All tools")
                .sheet(isPresented: $showsAll) {
                    ServiceToolsSheet(tools: tools) { showsAll = false }.coversToasts()
                }
            } else if tools.all.isEmpty {
                Panel {
                    Text(tools.count)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            } else {
                ForEach(Array(tools.all.enumerated()), id: \.offset) { _, tool in
                    ServiceToolRow(tool: tool, unfolded: $unfolded)
                }
            }
        }
    }
}

private struct ServiceToolsSheet: View {
    let tools: ServiceTools
    let done: () -> Void
    @State private var typed = ""
    @State private var kind = ""
    @State private var unfolded: String?
    @Environment(\.look) private var look

    private var chosen: String {
        tools.kinds.contains(kind) ? kind : tools.kinds.first ?? ""
    }

    private var found: [ServiceTool] {
        let words = typed.split(separator: " ")
        let isAll = tools.kinds.isEmpty || chosen == tools.kinds.first
        return tools.all.filter { tool in
            let said = "\(tool.name) \(tool.details?.about ?? "")"
            return (isAll || tool.kind == chosen)
                && words.allSatisfy { said.localizedCaseInsensitiveContains($0) }
        }
    }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                if let about = tools.about {
                    Text(about)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                }
                FilterField(words: "Search tools", typed: $typed, hasIcon: true).named("Search tools")
                if tools.kinds.count > 1 {
                    WordSegments(choices: tools.kinds, chosen: Binding(get: { chosen }, set: { kind = $0 }))
                }
                list
            }
            .padding(.horizontal, Layout.margin)
            .padding(.top, Layout.margin)
            .frame(maxWidth: Layout.form, maxHeight: .infinity, alignment: .topLeading)
            .frame(maxWidth: .infinity)
            .background(look.ink.ignoresSafeArea())
            .navigationTitle("Tools")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done", action: done)
                }
            }
        }
        .tint(look.text)
    }

    @ViewBuilder
    private var list: some View {
        let found = self.found
        if found.isEmpty {
            Text("No matches.")
                .font(.control)
                .foregroundStyle(look.quiet)
        } else {
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(Array(found.enumerated()), id: \.offset) { at, tool in
                        ServiceToolRow(tool: tool, unfolded: $unfolded)
                            .listedRow(isFirst: at == 0, isLast: at == found.count - 1)
                    }
                }
                if let leftOut = tools.leftOut {
                    Text(leftOut)
                        .font(.label)
                        .foregroundStyle(look.quiet)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                }
                Color.clear.frame(height: Layout.margin)
            }
            .scrollDismissesKeyboard(.immediately)
        }
    }
}

private struct ServiceToolRow: View {
    let tool: ServiceTool
    @Binding var unfolded: String?
    @Environment(\.look) private var look

    private var isOpen: Bool { tool.details != nil && unfolded == tool.name }

    var body: some View {
        Panel {
            VStack(alignment: .leading, spacing: 12) {
                if let details = tool.details {
                    Button {
                        unfolded = isOpen ? nil : tool.name
                    } label: {
                        head.contentShape(Rectangle())
                    }
                    .buttonStyle(Press())
                    .accessibilityElement(children: .combine)
                    .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
                    .named(tool.name)
                    if isOpen { ServiceToolDetailsView(details: details) }
                } else {
                    head.accessibilityElement(children: .combine)
                }
            }
        }
    }

    private var head: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(tool.name)
                    .font(.mono(Size.control, .semibold))
                    .foregroundStyle(look.text)
                    .multilineTextAlignment(.leading)
                if !isOpen, !tool.brief.isEmpty {
                    Text(tool.brief)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .lineLimitIfUsual()
                }
            }
            Spacer(minLength: 0)
            if let tag = tool.tag {
                Text(tag)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 6)
                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .fixedSize()
            }
            if tool.details != nil {
                Icon(name: "chevron-down", size: 14)
                    .foregroundStyle(look.quiet)
                    .rotationEffect(.degrees(isOpen ? 0 : -90))
            }
        }
        .frame(minHeight: 40)
    }
}

private struct ServiceToolDetailsView: View {
    let details: ServiceToolDetails
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            words(details.says)
            if !details.about.isEmpty {
                Text(details.about)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !details.takes.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Takes")
                        .font(.note)
                        .foregroundStyle(look.quiet)
                    ForEach(Array(details.takes.enumerated()), id: \.offset) { _, one in taken(one) }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .outlined(RoundedRectangle(cornerRadius: Rounded.card))
            }
            if details.isShortened { words("Some content isn't shown.") }
        }
        .padding(.bottom, 4)
    }

    private func words(_ words: String) -> some View {
        Text(words)
            .font(.control)
            .foregroundStyle(look.quiet)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func taken(_ one: ServiceToolTakes) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 8, isApart: false) {
                Text(one.name)
                    .font(.mono(Size.label))
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
            } second: {
                if !one.is.isEmpty { words(one.is) }
            }
            if !one.about.isEmpty { words(one.about) }
            if !one.choices.isEmpty {
                Text(one.choices)
                    .font(.mono(Size.label))
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
