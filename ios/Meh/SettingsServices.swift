import SwiftUI

struct SettingsSummary: Codable, Equatable, Sendable {
    let notifyFinished: Bool
    let devicesNeedsYou: Bool
    let profilesNeedsYou: Bool
    let connectorsNeedsYou: Bool
    let skillsNeedsYou: Bool
    let skillsSay: String
    let extensionsNeedsYou: Bool
    let searchDevices: Bool
    let searchProfiles: Bool
    let searchConnectors: Bool
    let searchSkills: Bool
    let searchExtensions: Bool

    static let empty = SettingsSummary(
        notifyFinished: true,
        devicesNeedsYou: false,
        profilesNeedsYou: false,
        connectorsNeedsYou: false,
        skillsNeedsYou: false,
        skillsSay: "",
        extensionsNeedsYou: false,
        searchDevices: false,
        searchProfiles: false,
        searchConnectors: false,
        searchSkills: false,
        searchExtensions: false
    )
}

struct ServiceAccount: Codable, Equatable, Sendable {
    let owner: String
    let words: String
    let about: String
    let needsYou: Bool
    let main: ServiceAct?
    let more: [ServiceAct]
    let doing: String?
    let isChecking: Bool
    let desktopNote: String?
    let inBrowser: Bool
}

struct LinkedSkills: Codable, Equatable, Sendable {
    let id: String
    let howMany: String
    let needsYou: Bool
}

struct ConnectorInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let owner: String
    let name: String
    let icon: String
    let host: String?
    let address: String
    let isOnTheDevice: Bool
    let subtitle: String
    let onlyFor: String?
    let usedIn: String?
    let mark: RowState?
    let needsYou: Bool
    let account: ServiceAccount
    let problems: [String]
    let skills: LinkedSkills?
    let aloud: String
}

struct SkillSourceOwner: Codable, Equatable, Sendable {
    let kind: String
    let id: String
    let label: String
}

struct SkillSourceSkill: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let about: String
    let says: String?
    let sum: String?
    let isOn: Bool
    let isDownloading: Bool
    let needsReview: Bool
    let canToggle: Bool
    let cantUse: Bool
    let review: SkillToReview?
}

struct SkillSourceInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let icon: String
    let onlyFor: String?
    let detail: String
    let isLoud: Bool
    let howMany: String
    let onCount: Int
    let needsYou: Bool
    let isReading: Bool
    let trouble: String?
    let checked: String?
    let hasMore: Bool
    let takesAll: Bool
    let search: Bool
    let owner: SkillSourceOwner?
    let skills: [SkillSourceSkill]
    let aloud: String
}

struct ExtensionProfileRef: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
}

struct ExtensionPageRef: Codable, Identifiable, Equatable, Sendable {
    let extensionId: String
    let page: String?
    let name: String
    let icon: String

    var id: String { "\(extensionId)/\(page ?? "")" }

    private enum CodingKeys: String, CodingKey {
        case extensionId = "extension", page, name, icon
    }
}

struct ExtensionInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let owner: String
    let name: String
    let icon: String
    let kind: String
    let isExperimental: Bool
    let host: String?
    let subtitle: String
    let usedIn: String?
    let mark: RowState?
    let needsYou: Bool
    let account: ServiceAccount?
    let setupNote: String?
    let problems: [String]
    let profiles: [ExtensionProfileRef]
    let pages: [ExtensionPageRef]
    let skills: LinkedSkills?
    let aloud: String
}

struct ConnectorsScreen: View {
    let back: () -> Void
    let openConnector: (String) -> Void
    @State private var typed = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: [ConnectorInfo] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return gateway.connectors }
        return gateway.connectors.filter { item in
            item.name.localizedStandardContains(query)
                || item.subtitle.localizedStandardContains(query)
                || (item.host?.localizedStandardContains(query) ?? false)
                || (item.onlyFor?.localizedStandardContains(query) ?? false)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Connectors", note: gateway.devicesAreOld ? gateway.devicesSay : nil, back: back) {
                EmptyView()
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if gateway.settingsSummary.searchConnectors || !typed.isEmpty {
                        FilterField(words: "Search connectors", typed: $typed, hasIcon: true)
                    }
                    if gateway.connectors.isEmpty {
                        Text("No connectors yet. Add one in the desktop app.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if shown.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    } else {
                        VStack(spacing: 1) {
                            ForEach(shown) { connector in
                                ConnectorRow(connector: connector) { openConnector(connector.id) }
                            }
                        }
                        .outlinedGroup()
                    }
                }
                .settingsPage(in: column)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
    }
}

private struct ConnectorRow: View {
    let connector: ConnectorInfo
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: connector.icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    NameAndDetail(
                        name: connector.name,
                        tag: connector.onlyFor,
                        detail: connector.subtitle,
                        isEmphasized: connector.mark == .needsYou,
                        truncatesHead: connector.host != nil && connector.mark != .needsYou
                    )
                    if let mark = connector.mark { StateMark(state: mark) }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(connector.aloud)
        .named(connector.name)
    }
}

struct ConnectorScreen: View {
    let id: String
    let back: () -> Void
    let openSkills: (String) -> Void
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var connector: ConnectorInfo? {
        gateway.connectors.first { $0.id == id }
    }

    private var tools: ServiceTools? {
        connector.flatMap { gateway.servicePage(of: $0.account.owner)?.tools }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let connector {
                TopBar(title: connector.name, note: connector.host, back: back) {
                    ServiceMenu(account: connector.account)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        ServiceAccountCard(account: connector.account)
                        if !connector.problems.isEmpty {
                            VStack(spacing: 1) {
                                ForEach(connector.problems, id: \.self) { problem in
                                    ProblemRow(words: problem)
                                }
                            }
                            .outlinedGroup()
                        }
                        if let tools { ServiceToolsGroup(tools: tools) }
                        if let skills = connector.skills {
                            VStack(spacing: 1) {
                                HubRow(
                                    icon: Icons.skill,
                                    title: "Skills",
                                    value: skills.howMany,
                                    needsYou: skills.needsYou
                                ) {
                                    openSkills(skills.id)
                                }
                            }
                            .outlinedGroup()
                        }
                        let facts = self.facts(of: connector)
                        if !facts.isEmpty {
                            RowGroup(title: "Details") {
                                ForEach(facts, id: \.label) { FactRow(label: $0.label, value: $0.value) }
                            }
                        }
                    }
                    .settingsPage(in: column)
                }
            } else {
                TopBar(title: "Connector", back: back) { EmptyView() }
                Text("This connector is no longer available.")
                    .font(.reading)
                    .foregroundStyle(look.quiet)
                    .settingsPage(in: column)
                Spacer()
            }
        }
        .background(look.ink)
        .looksAtService(connector?.account.owner)
    }

    private func facts(of connector: ConnectorInfo) -> [(label: String, value: String)] {
        var rows: [(String, String)] = []
        if let usedIn = connector.usedIn, !usedIn.isEmpty {
            rows.append(("Used in", usedIn))
        }
        if !connector.address.isEmpty, connector.address != connector.host {
            rows.append((connector.isOnTheDevice ? "Command" : "Address", connector.address))
        }
        return rows
    }
}

struct SkillsScreen: View {
    let back: () -> Void
    let openSource: (String) -> Void
    @State private var typed = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: [SkillSourceInfo] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return gateway.skillSources }
        return gateway.skillSources.filter { source in
            source.name.localizedStandardContains(query)
                || source.detail.localizedStandardContains(query)
                || (source.onlyFor?.localizedStandardContains(query) ?? false)
                || source.skills.contains {
                    $0.name.localizedStandardContains(query) || $0.about.localizedStandardContains(query)
                }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Skills", note: gateway.devicesAreOld ? gateway.devicesSay : nil, back: back) {
                EmptyView()
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if gateway.settingsSummary.searchSkills || !typed.isEmpty {
                        FilterField(words: "Search skills", typed: $typed, hasIcon: true)
                    }
                    if gateway.skillSources.isEmpty {
                        Text("No skills yet. Add a repository in the desktop app.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if shown.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    } else {
                        VStack(spacing: 1) {
                            ForEach(shown) { source in
                                SkillSourceRow(source: source) { openSource(source.id) }
                            }
                        }
                        .outlinedGroup()
                    }
                }
                .settingsPage(in: column)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
    }
}

private struct SkillSourceRow: View {
    let source: SkillSourceInfo
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: source.icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    NameAndDetail(
                        name: source.name,
                        tag: source.onlyFor,
                        detail: source.detail,
                        isEmphasized: source.isLoud
                    )
                    if source.isReading {
                        ProgressView().controlSize(.small)
                    } else if !source.howMany.isEmpty {
                        Text(source.howMany)
                            .font(.control)
                            .foregroundStyle(source.onCount > 0 ? look.text : look.quiet)
                            .monospacedDigit()
                            .lineLimit(1)
                    }
                    if source.needsYou {
                        StateMark(state: .needsYou)
                    } else if source.trouble != nil {
                        StateMark(state: .failed)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(source.aloud)
        .named(source.name)
    }
}

struct SkillSourceScreen: View {
    let id: String
    let back: () -> Void
    let openConnector: (String) -> Void
    let openExtension: (String) -> Void
    @State private var typed = ""
    @State private var reviewing: SkillToReview?
    @State private var confirmingOff: SkillSourceSkill?
    @State private var busyIds: Set<String> = []
    @State private var trouble: String?
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var source: SkillSourceInfo? {
        gateway.skillSources.first { $0.id == id }
    }

    private func filteredSkills(in source: SkillSourceInfo) -> [SkillSourceSkill] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return source.skills }
        return source.skills.filter {
            $0.name.localizedStandardContains(query) || $0.about.localizedStandardContains(query)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let source {
                TopBar(title: source.name, note: source.checked, back: back) { EmptyView() }
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        if let text = source.trouble {
                            VStack(spacing: 1) {
                                ProblemRow(words: text)
                            }
                            .outlinedGroup()
                        }
                        if source.isReading {
                            Panel {
                                HStack(spacing: 12) {
                                    ProgressView().controlSize(.small)
                                    Text("Reading skills")
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                }
                            }
                            .outlinedGroup()
                        }
                        if !source.skills.isEmpty {
                            let skills = filteredSkills(in: source)
                            VStack(alignment: .leading, spacing: 12) {
                                BesideOrBelow(alignment: .firstTextBaseline, spacing: 8) {
                                    Text("Skills")
                                        .font(.heading)
                                        .foregroundStyle(look.text)
                                        .accessibilityAddTraits(.isHeader)
                                } second: {
                                    if !source.howMany.isEmpty {
                                        Text(source.howMany)
                                            .font(.control)
                                            .foregroundStyle(look.quiet)
                                            .monospacedDigit()
                                    }
                                }
                                if source.search || !typed.isEmpty {
                                    FilterField(words: "Search skills", typed: $typed, hasIcon: true)
                                }
                                if skills.isEmpty {
                                    Text("No matches.")
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                } else {
                                    VStack(spacing: 1) {
                                        ForEach(skills) { skill in
                                            SkillItemRow(
                                                skill: skill,
                                                isBusy: busyIds.contains(skill.id),
                                                onReview: {
                                                    if let review = skill.review { reviewing = review }
                                                },
                                                onToggle: { nextOn in
                                                    if !nextOn && source.takesAll {
                                                        confirmingOff = skill
                                                    } else {
                                                        toggle(skill, in: source, on: nextOn)
                                                    }
                                                }
                                            )
                                        }
                                    }
                                    .outlinedGroup()
                                }
                                if source.hasMore {
                                    Text("Some items aren't shown")
                                        .font(.label)
                                        .foregroundStyle(look.quiet)
                                        .padding(.horizontal, 16)
                                }
                            }
                        } else if !source.isReading {
                            Text("No compatible skills found.")
                                .font(.reading)
                                .foregroundStyle(look.quiet)
                        }
                        if let trouble { FailedLine(words: trouble) }
                        if let owner = source.owner {
                            VStack(spacing: 1) {
                                HubRow(
                                    icon: owner.kind == "connector" ? Icons.connector : Icons.extensions,
                                    title: owner.label
                                ) {
                                    if owner.kind == "connector" {
                                        openConnector(owner.id)
                                    } else {
                                        openExtension(owner.id)
                                    }
                                }
                            }
                            .outlinedGroup()
                        }
                        if let group = source.onlyFor, !group.isEmpty {
                            RowGroup(title: "Details") {
                                FactRow(label: "Group", value: group)
                            }
                        }
                        if !gateway.manages {
                            Text("Review and change skills in the desktop app.")
                                .font(.label)
                                .foregroundStyle(look.quiet)
                                .padding(.horizontal, 16)
                        }
                    }
                    .settingsPage(in: column)
                }
                .scrollDismissesKeyboard(.interactively)
                .sheet(item: $confirmingOff) { skill in
                    ConfirmAction(
                        title: "Turn off \(skill.name)?", button: "Turn off",
                        says: "New skills from \(source.name) won't turn on automatically either."
                    ) {
                        toggle(skill, in: source, on: false)
                    }
                }
            } else {
                TopBar(title: "Skills", back: back) { EmptyView() }
                Text("This skill source is no longer available.")
                    .font(.reading)
                    .foregroundStyle(look.quiet)
                    .settingsPage(in: column)
                Spacer()
            }
        }
        .background(look.ink)
        .sheet(
            item: Binding(
                get: { reviewing.map(ReviewingItem.init) },
                set: { if $0 == nil { reviewing = nil } }
            )
        ) { item in
            SkillReview(skill: item.skill) { reviewing = nil }.coversToasts()
        }
    }

    private func toggle(_ skill: SkillSourceSkill, in source: SkillSourceInfo, on: Bool) {
        guard !busyIds.contains(skill.id) else { return }
        busyIds.insert(skill.id)
        trouble = nil
        Task {
            do {
                try await gateway.setSkill(source: source.id, skillId: skill.id, on: on, sum: skill.sum)
            } catch {
                trouble = error.localizedDescription
            }
            busyIds.remove(skill.id)
        }
    }
}

private struct ReviewingItem: Identifiable {
    let skill: SkillToReview
    var id: String { "\(skill.from):\(skill.id)" }
}

private struct SkillItemRow: View {
    let skill: SkillSourceSkill
    let isBusy: Bool
    let onReview: () -> Void
    let onToggle: (Bool) -> Void
    @Environment(\.look) private var look

    private var detail: String {
        skill.says ?? skill.about
    }

    var body: some View {
        if skill.canToggle {
            Button {
                onToggle(!skill.isOn)
            } label: {
                rowContent {
                    if isBusy {
                        ProgressView().controlSize(.small)
                    } else {
                        Switch(isOn: skill.isOn)
                    }
                }
            }
            .buttonStyle(Press())
            .disabled(isBusy)
            .accessibilityElement(children: .combine)
            .accessibilityValue(skill.isOn ? "On" : "Off")
            .accessibilityAddTraits([.isButton, .isToggle])
            .named(skill.name)
        } else if skill.review != nil {
            rowContent {
                HStack(spacing: 8) {
                    StateMark(state: .needsYou)
                    PlainButton(words: "Review", name: "Review \(skill.name)", action: onReview)
                }
            }
            .named(skill.name)
        } else {
            rowContent {
                if !skill.cantUse {
                    Text(skill.isOn ? "On" : "Off")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            }
            .accessibilityElement(children: .combine)
            .named(skill.name)
        }
    }

    private func rowContent<Trailing: View>(@ViewBuilder trailing: () -> Trailing) -> some View {
        Panel {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(skill.name)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .fixedSize(horizontal: false, vertical: true)
                    if !detail.isEmpty {
                        Text(detail)
                            .font(.control)
                            .foregroundStyle(skill.needsReview ? look.text : look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                trailing()
            }
        }
    }
}

struct ExtensionsScreen: View {
    let back: () -> Void
    let openExtension: (String) -> Void
    @State private var typed = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: [ExtensionInfo] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return gateway.extensions }
        return gateway.extensions.filter { item in
            item.name.localizedStandardContains(query)
                || item.kind.localizedStandardContains(query)
                || item.subtitle.localizedStandardContains(query)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Extensions", note: gateway.devicesAreOld ? gateway.devicesSay : nil, back: back) {
                EmptyView()
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if gateway.settingsSummary.searchExtensions || !typed.isEmpty {
                        FilterField(words: "Search extensions", typed: $typed, hasIcon: true)
                    }
                    if gateway.extensions.isEmpty {
                        Text("No extensions yet. Add one in the desktop app.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if shown.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    } else {
                        VStack(spacing: 1) {
                            ForEach(shown) { ext in
                                ExtensionRow(item: ext) { openExtension(ext.id) }
                            }
                        }
                        .outlinedGroup()
                    }
                }
                .settingsPage(in: column)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
    }
}

private struct ExtensionRow: View {
    let item: ExtensionInfo
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: item.icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    NameAndDetail(
                        name: item.name,
                        tag: item.isExperimental ? "Experimental" : nil,
                        detail: item.subtitle,
                        isEmphasized: item.mark == .needsYou
                    )
                    if let mark = item.mark { StateMark(state: mark) }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(item.aloud)
        .named(item.name)
    }
}

struct ExtensionScreen: View {
    let id: String
    let back: () -> Void
    let openProfile: (String) -> Void
    let openSkills: (String) -> Void
    let openPage: (Where) -> Void
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var item: ExtensionInfo? {
        gateway.extensions.first { $0.id == id }
    }

    private var tools: ServiceTools? {
        item?.account.flatMap { gateway.servicePage(of: $0.owner)?.tools }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let item {
                TopBar(title: item.name, note: item.host, back: back) {
                    ServiceMenu(account: item.account)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        if let account = item.account {
                            ServiceAccountCard(account: account)
                        }
                        if let setupNote = item.setupNote {
                            Panel {
                                HStack(spacing: 12) {
                                    StateMark(state: .needsYou)
                                    Text(setupNote)
                                        .font(.control)
                                        .foregroundStyle(look.text)
                                        .fixedSize(horizontal: false, vertical: true)
                                    Spacer(minLength: 0)
                                }
                            }
                            .outlinedGroup()
                        }
                        if !item.problems.isEmpty {
                            VStack(spacing: 1) {
                                ForEach(item.problems, id: \.self) { problem in
                                    ProblemRow(words: problem)
                                }
                            }
                            .outlinedGroup()
                        }
                        if !item.profiles.isEmpty {
                            RowGroup(title: "Profiles") {
                                ForEach(item.profiles) { profile in
                                    HubRow(icon: Icons.profile, title: profile.name) {
                                        openProfile(profile.id)
                                    }
                                }
                            }
                        }
                        if !item.pages.isEmpty {
                            RowGroup(title: "Pages") {
                                ForEach(item.pages) { page in
                                    HubRow(icon: page.icon, title: page.name) {
                                        openPage(Where(page: page.extensionId, named: page.page))
                                    }
                                }
                            }
                        }
                        if let tools { ServiceToolsGroup(tools: tools) }
                        if let skills = item.skills {
                            VStack(spacing: 1) {
                                HubRow(
                                    icon: Icons.skill,
                                    title: "Skills",
                                    value: skills.howMany,
                                    needsYou: skills.needsYou
                                ) {
                                    openSkills(skills.id)
                                }
                            }
                            .outlinedGroup()
                        }
                        RowGroup(title: "Details") {
                            FactRow(label: "Type", value: item.kind)
                            if let usedIn = item.usedIn, !usedIn.isEmpty {
                                FactRow(label: "Used in", value: usedIn)
                            }
                        }
                        if item.account == nil, item.setupNote == nil, item.profiles.isEmpty, item.pages.isEmpty, item.skills == nil {
                            Text("Manage this extension in the desktop app.")
                                .font(.label)
                                .foregroundStyle(look.quiet)
                                .padding(.horizontal, 16)
                        }
                    }
                    .settingsPage(in: column)
                }
            } else {
                TopBar(title: "Extension", back: back) { EmptyView() }
                Text("This extension is no longer available.")
                    .font(.reading)
                    .foregroundStyle(look.quiet)
                    .settingsPage(in: column)
                Spacer()
            }
        }
        .background(look.ink)
        .looksAtService(item?.account?.owner)
    }
}

private struct ServiceAccountCard: View {
    let account: ServiceAccount
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(spacing: 1) {
                Panel {
                    HStack(spacing: 12) {
                        if account.needsYou {
                            StateMark(state: .needsYou)
                        }
                        BesideOrBelow(spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(account.words)
                                    .font(.sans(Size.control, .medium))
                                    .foregroundStyle(look.text)
                                    .fixedSize(horizontal: false, vertical: true)
                                if !account.about.isEmpty {
                                    Text(account.about)
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            .multilineTextAlignment(.leading)
                        } second: {
                            if account.inBrowser {
                                PlainButton(words: "Cancel") { gateway.stopSignIn() }
                            } else if let doing = account.doing {
                                waiting(doing)
                            } else if let main = account.main {
                                PlainButton(words: main.words) { gateway.act(main, on: account.owner) }
                            }
                        }
                    }
                }
                if account.isChecking {
                    Panel(isSlim: true) { waiting("Checking") }
                }
                if let access = gateway.servicePage(of: account.owner)?.access {
                    ServiceAccessRow(access: access)
                }
            }
            .outlinedGroup()
            if let note = account.desktopNote {
                Text(note)
                    .font(.label)
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 16)
            }
        }
    }

    private func waiting(_ words: String) -> some View {
        HStack(spacing: 10) {
            Spinner(size: Size.icon)
            Text(words)
                .font(.control)
                .foregroundStyle(look.quiet)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct ProblemRow: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            HStack(spacing: 12) {
                StateMark(state: .failed)
                Text(words)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
        }
    }
}
