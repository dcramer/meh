import SwiftUI

struct WaysToPay: Codable, Equatable, Sendable {
    let plans: [PlanChoice]
    let whoseKeys: String?
    let keys: [KeyChoice]
}

struct PlanChoice: Codable, Equatable, Sendable {
    let harness: String
    let icon: String
    let by: String
    let name: String
    let detail: String
}

struct KeyAgent: Codable, Identifiable, Equatable, Sendable {
    let harness: String
    let name: String
    let icon: String
    let detail: String?
    let isOn: Bool?
    let isTurnedOff: Bool?
    var id: String { harness }
}

struct KeyChoice: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let harness: String?
    let name: String
    let title: String
    let icon: String
    let starts: String
    let needsAName: Bool
    let says: String
    let agents: [KeyAgent]
}

struct KeyModel: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let says: String
    let isOn: Bool
    let canTurn: Bool
}

struct ModelFamily: Codable, Identifiable, Equatable, Sendable {
    enum Ticked: String, Codable, Sendable {
        case none, some, all
    }

    let name: String
    let says: String?
    let ticked: Ticked
    let turns: [String]
    let turnsOn: Bool
    let canTurn: Bool
    let front: [KeyModel]
    let older: [KeyModel]
    var id: String { name }
}

struct KeyModels: Codable, Equatable, Sendable {
    let search: String?
    let openAtOnce: Bool
    let families: [ModelFamily]
}

struct ProfileLimits: Codable, Equatable, Sendable {
    let windows: [Usage.Window]
    let note: String?
}

struct KeyPage: Codable, Equatable, Sendable {
    let key: String
    let credit: String?
    let addCredit: String?
    let limits: ProfileLimits?
    let agents: [KeyAgent]
    let on: String
    let needsAModel: Bool
    let modelsAreFor: String
    let models: KeyModels?
    let waits: String?
    let isComing: Bool
}

private struct TurningOff {
    let agent: String
    let asks: String
    let says: String
}

struct KeyLimits: View {
    let key: String
    let pace: String?
    @Environment(\.openURL) private var openURL
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if let page = gateway.keyPage, page.key == key {
            if let credit = page.credit {
                RowGroup(title: "Credit") {
                    Panel {
                        BesideOrBelow(spacing: 12) {
                            Text(credit)
                                .font(.sans(Size.control, .medium))
                                .foregroundStyle(look.text)
                        } second: {
                            if let url = page.addCredit.flatMap(URL.init(string:)) {
                                PlainButton(words: "Add credit") { openURL(url) }
                            }
                        }
                    }
                }
            }
            if let limits = page.limits { LimitsGroup(limits: limits, pace: pace) }
        }
    }
}

struct KeySections: View {
    let key: String
    let name: String
    @State private var picking = false
    @State private var turningOff: TurningOff?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 28) {
            if gateway.manages, let page = gateway.keyPage, page.key == key {
                RowGroup(title: "Agents that may use it") {
                    ForEach(page.agents) { agent in
                        let isOn = agent.isOn ?? false
                        AgentRow(agent: agent, isOn: isOn) { turn(agent.harness, on: !isOn) }
                            .confirmationDialog(
                                turningOff.map { "\($0.asks) \($0.says)" } ?? "",
                                isPresented: Binding(
                                    get: { turningOff?.agent == agent.harness },
                                    set: { if !$0 { turningOff = nil } }
                                ),
                                titleVisibility: .visible,
                                presenting: turningOff
                            ) { its in
                                Button("Turn off", role: .destructive) { turn(its.agent, on: false, sure: true) }
                            }
                    }
                }
                Button {
                    picking = true
                } label: {
                    Panel {
                        HStack(spacing: 12) {
                            BesideOrBelow(spacing: 12) {
                                Text("Models")
                                    .font(.sans(Size.control, .semibold))
                                    .foregroundStyle(look.text)
                            } second: {
                                Text(page.on)
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                            }
                            if page.needsAModel { StateMark(state: .needsYou) }
                            Icon(name: "chevron-right", size: 14)
                                .foregroundStyle(look.quiet)
                        }
                    }
                }
                .buttonStyle(Press())
                .named("Models")
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
            }
        }
        .onAppear { gateway.tell(["ask": "look_at_key", "key": key]) }
        .onChange(of: key) { gateway.tell(["ask": "look_at_key", "key": key]) }
        .onDisappear { gateway.tell(["ask": "look_at_key", "key": NSNull()]) }
        .sheet(isPresented: $picking) {
            KeyModelsSheet(key: key, name: name) { picking = false }
        }
    }

    private func turn(_ agent: String, on: Bool, sure: Bool = false) {
        Task {
            let ask: [String: Any] = ["ask": "turn_key_agent", "key": key, "harness": agent, "on": on, "sure": sure]
            guard let stops = try? await gateway.askObject(ask),
                let asks = stops["asks"] as? String,
                let says = stops["says"] as? String
            else { return }
            turningOff = TurningOff(agent: agent, asks: asks, says: says)
        }
    }
}

struct LimitsGroup: View {
    let limits: ProfileLimits
    var pace: String?
    @Environment(\.look) private var look

    var body: some View {
        RowGroup(title: "Limits") {
            Panel {
                VStack(alignment: .leading, spacing: 14) {
                    ForEach(limits.windows, id: \.name) { LimitMeter(window: $0) }
                    if let note = limits.note ?? pace {
                        Text(note)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 6)
            }
        }
    }
}

struct AgentRow: View {
    let agent: KeyAgent
    let isOn: Bool
    let turn: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: turn) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: agent.icon)
                        .foregroundStyle(look.code)
                        .frame(width: 24)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(agent.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                        if let detail = agent.detail {
                            Text(detail)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer(minLength: 0)
                    Switch(isOn: isOn)
                }
                .opacity(agent.isTurnedOff == true ? 0.5 : 1)
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
        .named(agent.name)
        .disabled(agent.isTurnedOff == true)
    }
}

struct KeyModelsSheet: View {
    let key: String
    let name: String
    let done: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        NavigationStack {
            KeyModelsList(key: key)
                .navigationTitle("Models in \(name)")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done", action: done)
                    }
                }
        }
        .tint(look.text)
    }
}

struct KeyModelsList: View {
    let key: String
    @State private var typed = ""
    @State private var unfolded: Set<String> = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var page: KeyPage? {
        gateway.keyPage.flatMap { $0.key == key ? $0 : nil }
    }

    private var words: [Substring] { typed.split(separator: " ") }

    private func found(in models: KeyModels) -> [KeyModel] {
        models.families.flatMap { $0.front + $0.older }.filter { model in
            words.allSatisfy { "\(model.name) \(model.id)".localizedCaseInsensitiveContains($0) }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let page {
                BesideOrBelow(alignment: .top, spacing: 16) {
                    Text(page.modelsAreFor)
                        .fixedSize(horizontal: false, vertical: true)
                } second: {
                    Text(page.on)
                        .fixedSize()
                }
                .font(.note)
                .foregroundStyle(look.quiet)
            }
            if let models = page?.models {
                let found = found(in: models)
                if let prompt = models.search { search(prompt) }
                if found.isEmpty {
                    Text("No matches.")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 2) { rows(of: models, found: found) }
                            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                            .padding(.bottom, Layout.margin)
                    }
                    .scrollDismissesKeyboard(.immediately)
                }
            } else {
                HStack(spacing: 12) {
                    if page?.isComing ?? true { ProgressView() }
                    Text(page?.waits ?? "Getting its models")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
        }
        .padding(.horizontal, Layout.margin)
        .padding(.top, Layout.margin)
        .frame(maxWidth: Layout.form, maxHeight: .infinity, alignment: .topLeading)
        .frame(maxWidth: .infinity)
        .background(look.ink.ignoresSafeArea())
        .onAppear { gateway.tell(["ask": "look_at_key", "key": key]) }
    }

    private func search(_ prompt: String) -> some View {
        TextField(prompt, text: $typed, prompt: Text(prompt).foregroundStyle(look.quiet))
            .font(.control)
            .foregroundStyle(look.text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .padding(.horizontal, 12)
            .holdsText()
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
            .named("Search models")
    }

    @ViewBuilder
    private func rows(of models: KeyModels, found: [KeyModel]) -> some View {
        if words.isEmpty {
            ForEach(models.families) { family in
                let isOpen = unfolded.contains(family.name) != models.openAtOnce
                familyRow(family, isOpen: isOpen)
                if isOpen {
                    ForEach(family.front) { modelRow($0, isWithin: true) }
                    if !family.older.isEmpty {
                        let older = "older \(family.name)"
                        olderRow(family.older.count, isOpen: unfolded.contains(older)) { fold(older) }
                        if unfolded.contains(older) {
                            ForEach(family.older) { modelRow($0, isWithin: true) }
                        }
                    }
                }
            }
        } else {
            ForEach(found) { modelRow($0, isWithin: false) }
        }
    }

    private func familyRow(_ family: ModelFamily, isOpen: Bool) -> some View {
        Panel {
            HStack(spacing: 0) {
                Button {
                    turn(family.turns, on: family.turnsOn)
                } label: {
                    Tick(ticked: family.ticked)
                        .opacity(family.canTurn ? 1 : 0.5)
                        .frame(width: Size.row, height: Size.row)
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .padding(.leading, -12)
                .disabled(!family.canTurn)
                .accessibilityAddTraits(.isToggle)
                .accessibilityValue(family.ticked == .all ? "On" : family.ticked == .some ? "Some on" : "Off")
                .accessibilityLabel("All \(family.name) models")
                .named("All \(family.name) models")
                Button {
                    fold(family.name)
                } label: {
                    HStack(spacing: 12) {
                        BesideOrBelow(spacing: 12) {
                            Text(family.name)
                                .font(.sans(Size.control, .semibold))
                                .foregroundStyle(look.text)
                        } second: {
                            if let says = family.says {
                                Text(says)
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                            }
                        }
                        chevron(isOpen)
                    }
                    .holdsText()
                    .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
                .named(family.name)
            }
        }
    }

    private func olderRow(_ count: Int, isOpen: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Panel {
                HStack(spacing: 12) {
                    Text("Older and other")
                        .font(.control)
                        .foregroundStyle(look.text)
                    Spacer(minLength: 0)
                    Text("\(count)")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                    chevron(isOpen)
                }
                .padding(.leading, 32)
            }
        }
        .buttonStyle(Press())
        .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
    }

    private func modelRow(_ model: KeyModel, isWithin: Bool) -> some View {
        Button {
            turn([model.id], on: !model.isOn)
        } label: {
            Panel {
                HStack(spacing: 12) {
                    Tick(ticked: model.isOn ? .all : .none)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(model.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                        if !model.says.isEmpty {
                            Text(model.says)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                        }
                    }
                }
                .padding(.leading, isWithin ? 32 : 0)
                .opacity(model.canTurn ? 1 : 0.5)
            }
        }
        .buttonStyle(Press())
        .disabled(!model.canTurn)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(model.isOn ? "On" : "Off")
        .named(model.name)
    }

    private func chevron(_ isOpen: Bool) -> some View {
        Icon(name: "chevron-down", size: 14)
            .foregroundStyle(look.quiet)
            .rotationEffect(.degrees(isOpen ? 0 : -90))
    }

    private func fold(_ what: String) {
        unfolded.formSymmetricDifference([what])
    }

    private func turn(_ models: [String], on: Bool) {
        gateway.tell(["ask": "turn_key_models", "key": key, "models": models, "on": on])
    }
}

private struct Tick: View {
    let ticked: ModelFamily.Ticked
    @Environment(\.look) private var look

    var body: some View {
        RoundedRectangle(cornerRadius: 5)
            .fill(ticked == .none ? look.raise3 : look.text)
            .frame(width: 20, height: 20)
            .overlay {
                switch ticked {
                case .none: EmptyView()
                case .some: Rectangle().fill(look.ink).frame(width: 10, height: 2)
                case .all: Icon(name: "check", size: 14).foregroundStyle(look.ink)
                }
            }
            .accessibilityHidden(true)
    }
}
