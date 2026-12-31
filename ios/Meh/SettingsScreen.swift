import SwiftUI

enum SettingsRoute: Hashable {
    case profiles
    case profile(String)
    case devices
    case device(String)
    case connectors
    case connector(String)
    case skills
    case skillSource(String)
    case extensions
    case extensionDetail(String)
    case speech
    case words
    case about
    case credits
    case licenses
}

struct SettingsScreen: View {
    let open: (SettingsRoute) -> Void
    @State private var unpairing = false
    @State private var trouble: String?
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var profileSummary: String {
        gateway.profiles.isEmpty ? "" : "\(gateway.profiles.count)"
    }

    private var connectorSummary: String {
        gateway.connectors.isEmpty ? "" : "\(gateway.connectors.count)"
    }

    private var extensionSummary: String {
        gateway.extensions.isEmpty ? "" : "\(gateway.extensions.count)"
    }

    private var whatUnpairingDoes: String {
        let name = gateway.gatewayName ?? "your gateway"
        switch gateway.standing {
        case .offline:
            return "It forgets \(name), which can't be reached, so remove this \(Platform.device) there too."
        case .suspended:
            return "It forgets \(name). This \(Platform.device) is blocked, so remove it there too."
        default:
            return "It forgets \(name), and the gateway forgets it."
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Settings", backToThreads: true) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    let summary = gateway.settingsSummary
                    RowGroup(title: "Gateway") {
                        HubRow(
                            icon: Icons.computer,
                            title: "Devices",
                            value: gateway.devicesSay,
                            needsYou: summary.devicesNeedsYou
                        ) {
                            open(.devices)
                        }
                        HubRow(
                            icon: Icons.profile,
                            title: "Profiles",
                            value: profileSummary,
                            needsYou: summary.profilesNeedsYou
                        ) {
                            open(.profiles)
                        }
                        HubRow(
                            icon: Icons.connector,
                            title: "Connectors",
                            value: connectorSummary,
                            needsYou: summary.connectorsNeedsYou
                        ) {
                            open(.connectors)
                        }
                        HubRow(
                            icon: Icons.skill,
                            title: "Skills",
                            value: summary.skillsSay,
                            needsYou: summary.skillsNeedsYou
                        ) {
                            open(.skills)
                        }
                        HubRow(
                            icon: Icons.extensions,
                            title: "Extensions",
                            value: extensionSummary,
                            needsYou: summary.extensionsNeedsYou
                        ) {
                            open(.extensions)
                        }
                    }
                    RowGroup(title: "This \(Platform.device)") {
                        ThemeRow()
                        NotifyRow()
                        HubRow(icon: "mic", title: "Speech to text", value: gateway.speech.summary) {
                            open(.speech)
                        }
                        if gateway.lock.canChange { LockRow() }
                    }
                    VStack(spacing: 2) {
                        HubRow(icon: Icons.meh, title: "About meh") {
                            open(.about)
                        }
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    if let trouble = trouble ?? gateway.lock.trouble { FailedLine(words: trouble) }
                    Button { unpairing = true } label: {
                        Panel {
                            HStack(spacing: 14) {
                                Icon(name: Icons.offline)
                                    .foregroundStyle(look.failed)
                                    .frame(width: 24)
                                Text("Unpair this \(Platform.device)")
                                    .font(.sans(Size.control, .semibold))
                                    .foregroundStyle(look.failed)
                                Spacer(minLength: 0)
                            }
                        }
                    }
                    .buttonStyle(Press())
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    .named("Unpair this \(Platform.device)")
                    .confirmationDialog(
                        "Unpair this \(Platform.device)? \(whatUnpairingDoes)",
                        isPresented: $unpairing,
                        titleVisibility: .visible
                    ) {
                        Button("Unpair this \(Platform.device)", role: .destructive) {
                            trouble = nil
                            Task {
                                do {
                                    _ = try await gateway.ask(["ask": "forget"])
                                } catch {
                                    trouble = error.localizedDescription
                                }
                            }
                        }
                    }
                }
                .settingsPage(in: column)
            }
        }
        .background(look.ink)
        .onAppear { gateway.lock.trouble = nil }
        .onDisappear { gateway.lock.trouble = nil }
    }
}

struct ProfilesScreen: View {
    let back: () -> Void
    let openProfile: (String) -> Void
    @State private var addingProfile = false
    @State private var typed = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var canAdd: Bool {
        gateway.devices.contains { $0.worker && $0.online }
    }

    private var shown: [ProfileInfo] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return gateway.profiles }
        return gateway.profiles.filter { profile in
            profile.name.localizedStandardContains(query)
                || profile.account.localizedStandardContains(query)
                || profile.agent.localizedStandardContains(query)
                || (profile.group?.localizedStandardContains(query) ?? false)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Profiles", back: back) {
                if gateway.manages {
                    IconButton(icon: "plus", name: "Add profile") { addingProfile = true }
                        .disabled(!canAdd)
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if gateway.settingsSummary.searchProfiles || !typed.isEmpty {
                        FilterField(words: "Search profiles", typed: $typed, hasIcon: true)
                    }
                    if gateway.profiles.isEmpty {
                        VStack(alignment: .leading, spacing: 14) {
                            Text("A profile is a plan or a key, and the agents that use it.")
                                .font(.reading)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                            if gateway.manages {
                                PlainButton(words: "Add profile") { addingProfile = true }
                                    .disabled(!canAdd)
                            } else {
                                Text("Add one in the desktop app.")
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                            }
                        }
                    } else if shown.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    } else {
                        VStack(spacing: 2) {
                            ForEach(shown) { profile in
                                ProfileRow(profile: profile) { openProfile(profile.id) }
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                        if typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, let usage = gateway.usage {
                            UsedByDay(period: usage.period, says: usage.says, days: usage.days)
                        }
                    }
                }
                .settingsPage(in: column)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
        .modifier(FollowsUsage(by: "page"))
        .sheet(isPresented: $addingProfile) {
            AddProfileSheet { added in openProfile(added) }.coversToasts()
        }
    }
}

struct DevicesScreen: View {
    let back: () -> Void
    let openDevice: (String) -> Void
    @State private var typed = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: [DeviceInfo] {
        let query = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return gateway.devices }
        return gateway.devices.filter { device in
            device.name.localizedStandardContains(query)
                || device.system.localizedStandardContains(query)
                || device.agentNames.localizedStandardContains(query)
                || device.tags.contains { $0.localizedStandardContains(query) }
        }
    }

    private var computers: [DeviceInfo] {
        shown.filter { $0.worker || $0.gateway }
    }

    private var clients: [DeviceInfo] {
        shown.filter { !$0.worker && !$0.gateway }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Devices", note: gateway.devicesAreOld ? gateway.devicesSay : nil, back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if gateway.settingsSummary.searchDevices || !typed.isEmpty {
                        FilterField(words: "Search devices", typed: $typed, hasIcon: true)
                    }
                    if !computers.isEmpty {
                        VStack(spacing: 2) {
                            ForEach(computers) { device in
                                DeviceRow(device: device) { openDevice(device.id) }
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    }
                    if !clients.isEmpty {
                        RowGroup(title: "Clients") {
                            ForEach(clients) { device in
                                DeviceRow(device: device) { openDevice(device.id) }
                            }
                        }
                    }
                    if shown.isEmpty, !gateway.devices.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
                }
                .settingsPage(in: column)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
    }
}

struct DeviceScreen: View {
    let id: String
    let back: () -> Void
    let openThread: (String) -> Void
    @State private var renaming = false
    @State private var newName = ""
    @State private var removing = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var device: DeviceInfo? {
        gateway.devices.first { $0.id == id }
    }

    private var load: DeviceLoad? {
        gateway.deviceLoad.flatMap { $0.device == id ? $0 : nil }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let device {
                let canRename = (device.canRename ?? false) && !gateway.devicesAreOld
                let canManage = (device.canManage ?? false) && !gateway.devicesAreOld
                TopBar(title: device.name, note: note(of: device), back: back) {
                    if canRename || canManage {
                        Menu {
                            if canRename {
                                Button("Rename") {
                                    newName = device.name
                                    renaming = true
                                }
                            }
                            if canManage {
                                if device.suspended == true {
                                    Button("Unblock") { gateway.resumeDevice(device.id) }
                                } else {
                                    Button("Block") { gateway.suspendDevice(device.id) }
                                }
                                Divider()
                                Button("Remove…", role: .destructive) { removing = true }
                            }
                        } label: {
                            Icon(name: "ellipsis", size: Size.iconAlone)
                                .foregroundStyle(look.quiet)
                                .frame(width: Size.row, height: Size.row)
                                .contentShape(Rectangle())
                        }
                        .menuIndicator(.hidden)
                        .menuStyle(.button)
                        .buttonStyle(.plain)
                        .accessibilityLabel("More")
                        .named("More")
                    }
                }
                .alert("Rename device", isPresented: $renaming) {
                    TextField("Name", text: $newName)
                    Button("Cancel", role: .cancel) {}
                    Button("Rename") {
                        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty {
                            gateway.renameDevice(device.id, name: trimmed)
                        }
                    }
                }
                .confirmationDialog(
                    "Remove \(device.name)? It will disconnect immediately. You can add it again later.",
                    isPresented: $removing,
                    titleVisibility: .visible
                ) {
                    Button("Remove device", role: .destructive) {
                        gateway.removeDevice(device.id)
                        back()
                    }
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        if !device.needs.isEmpty {
                            VStack(spacing: 2) {
                                ForEach(device.needs, id: \.self) { NeedRow(need: $0) }
                            }
                            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                        }
                        if device.worker, let load {
                            DeviceLoadSection(load: load, openThread: openThread)
                        }
                        let switches = device.switches ?? []
                        if !switches.isEmpty {
                            let canEdit = (device.canChangeScopes ?? false) && !gateway.devicesAreOld
                            VStack(alignment: .leading, spacing: 8) {
                                RowGroup(title: "Permissions") {
                                    ForEach(switches, id: \.scope) { item in
                                        ClientSwitchRow(deviceId: device.id, item: item, canEdit: canEdit)
                                    }
                                }
                                if device.you {
                                    Text("Change these permissions on another device.")
                                        .font(.note)
                                        .foregroundStyle(look.quiet)
                                        .padding(.horizontal, 4)
                                }
                            }
                        }
                        let facts = self.facts(of: device)
                        if !facts.isEmpty {
                            RowGroup(title: "Details") {
                                ForEach(facts, id: \.label) { FactRow(label: $0.label, value: $0.value) }
                            }
                        }
                        if device.worker, let cleaned = load?.cleaned {
                            DeviceCleanedSection(cleaned: cleaned, openThread: openThread)
                        }
                    }
                    .settingsPage(in: column)
                }
            } else {
                TopBar(title: "Device", back: back) { EmptyView() }
                Spacer()
            }
        }
        .background(look.ink)
        .task(id: "\(id)-\(device?.worker ?? false)") {
            guard device?.worker == true else { return }
            while !Task.isCancelled {
                gateway.tell(["ask": "device_load", "device": id])
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .onDisappear {
            gateway.tell(["ask": "device_load", "device": NSNull()])
        }
    }

    private func note(of device: DeviceInfo) -> String {
        let status = status(of: device)
        guard gateway.devicesAreOld else { return status }
        if status.isEmpty { return gateway.devicesSay }
        return "\(gateway.devicesSay): \(status.prefix(1).lowercased() + status.dropFirst())"
    }

    private func status(of device: DeviceInfo) -> String {
        if device.you { return "This \(Platform.device)" }
        if device.gateway {
            return "Gateway, \(device.state.prefix(1).lowercased() + device.state.dropFirst())"
        }
        if !device.worker, let kind = device.kind, !kind.isEmpty {
            return device.state.isEmpty ? kind : "\(kind), \(device.state.prefix(1).lowercased() + device.state.dropFirst())"
        }
        return device.state
    }

    private func facts(of device: DeviceInfo) -> [(label: String, value: String)] {
        [
            ("System", device.system),
            ("Graphics", device.graphics ?? ""),
            ("Version", device.release),
            ("Agents", device.agentNames),
            ("Tags", device.tags.joined(separator: ", ")),
        ].filter { !$0.1.isEmpty }
    }
}

struct SpeechScreen: View {
    let back: () -> Void
    let openWords: () -> Void
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var wordSummary: String {
        gateway.words.isEmpty ? "" : "\(gateway.words.count)"
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Speech to text", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    VStack(alignment: .leading, spacing: 12) {
                        VStack(spacing: 2) {
                            ForEach(gateway.speech.engines) { EngineRow(engine: $0) }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                        Text("Your voice never leaves this \(Platform.device).")
                            .font(.besideTitle)
                            .foregroundStyle(look.quiet)
                            .padding(.horizontal, 16)
                    }
                    RowGroup(title: "Shared on gateway") {
                        HubRow(icon: Icons.vocabulary, title: "Names and words", value: wordSummary, action: openWords)
                    }
                }
                .settingsPage(in: column)
            }
        }
        .background(look.ink)
    }
}

extension View {
    func settingsPage(in column: Column) -> some View {
        padding(.horizontal, column.margin)
            .padding(.vertical, Layout.margin)
            .frame(maxWidth: Layout.form, alignment: .leading)
            .frame(maxWidth: .infinity)
    }
}

private struct NotifyRow: View {
    @Environment(Gateway.self) private var gateway
    @Environment(\.openURL) private var openURL
    @Environment(\.look) private var look

    private var summary: SettingsSummary { gateway.settingsSummary }

    var body: some View {
        if Notifications.shared.isDenied {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: Icons.notifications)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    BesideOrBelow(spacing: 12) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text("Notifications are off")
                                .font(.sans(Size.control, .semibold))
                                .foregroundStyle(look.text)
                            Text("Turn them on in system settings to hear from meh.")
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .multilineTextAlignment(.leading)
                    } second: {
                        if let url = URL(string: UIApplication.openNotificationSettingsURLString) {
                            PlainButton(words: "Settings") { openURL(url) }
                        }
                    }
                }
            }
        } else {
            let isOn = summary.notifyFinished
            Button {
                gateway.setNotifyFinished(!isOn)
            } label: {
                Panel {
                    HStack(spacing: 14) {
                        Icon(name: Icons.notifications)
                            .foregroundStyle(look.quiet)
                            .frame(width: 24)
                        VStack(alignment: .leading, spacing: 1) {
                            Text("Notify me when a thread finishes")
                                .font(.sans(Size.control, .semibold))
                                .foregroundStyle(look.text)
                                .fixedSize(horizontal: false, vertical: true)
                            Text("You'll always hear when one needs you.")
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Switch(isOn: isOn)
                    }
                }
            }
            .buttonStyle(Press())
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Notify me when a thread finishes")
            .accessibilityValue(isOn ? "On" : "Off")
            .accessibilityAddTraits([.isButton, .isToggle])
            .named("Notify me when a thread finishes")
        }
    }
}

struct HubRow: View {
    let icon: String
    let title: String
    var value: String = ""
    var needsYou: Bool = false
    let action: () -> Void
    @Environment(\.look) private var look

    private var spokenValue: String {
        switch (value.isEmpty, needsYou) {
        case (true, false): ""
        case (true, true): "Needs you"
        case (false, false): value
        case (false, true): "\(value), needs you"
        }
    }

    var body: some View {
        Button(action: action) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    BesideOrBelow(spacing: 14, least: 8) {
                        Text(title)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                            .lineLimitIfUsual()
                    } second: {
                        if !value.isEmpty {
                            Text(value)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .lineLimitIfUsual()
                        }
                    }
                    .multilineTextAlignment(.leading)
                    if needsYou {
                        StateMark(state: .needsYou)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(title)
        .accessibilityValue(spokenValue)
        .named(title)
    }
}

struct FactRow: View {
    let label: String
    let value: String
    @Environment(\.look) private var look

    var body: some View {
        Panel(isSlim: true) {
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 16) {
                Text(label)
                    .font(.sans(Size.control, .medium))
                    .foregroundStyle(look.quiet)
            } second: {
                Text(value)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .multilineTextAlignment(.trailing)
            }
            .padding(.vertical, 10)
        }
        .accessibilityElement(children: .combine)
    }
}

struct NameAndDetail: View {
    let name: String
    var tag: String?
    let detail: String
    var isEmphasized = false
    var isFaint = false
    var truncatesHead = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 8) {
                Text(name)
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                    .lineLimitIfUsual()
                if let tag {
                    Text(tag)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, 6)
                        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                }
            }
            if !detail.isEmpty {
                Text(detail)
                    .font(.control)
                    .foregroundStyle(isEmphasized ? look.text : look.quiet)
                    .truncationMode(truncatesHead ? .head : .tail)
                    .lineLimitIfUsual()
                    .opacity(isFaint ? 0.6 : 1)
            }
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct ProfileRow: View {
    let profile: ProfileInfo
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: profile.icon, size: 22)
                        .foregroundStyle(look.code)
                        .frame(width: 24)
                    NameAndDetail(
                        name: profile.name, tag: profile.group, detail: profile.says, isEmphasized: profile.isLow)
                    if profile.needsYou {
                        StateMark(state: .needsYou)
                    } else if profile.hasUpdate {
                        Icon(name: "arrow-up", size: 14)
                            .foregroundStyle(look.quiet)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityLabel(profile.aloud)
        .named(profile.name)
    }
}

private struct ClientSwitchRow: View {
    let deviceId: String
    let item: ClientSwitch
    let canEdit: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        Button {
            if canEdit {
                gateway.turnScope(device: deviceId, scope: item.scope, on: !item.on)
            }
        } label: {
            Panel {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.title)
                            .font(.control)
                            .foregroundStyle(look.text)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(item.detail)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Switch(isOn: item.on)
                        .opacity(canEdit ? 1 : 0.5)
                }
            }
        }
        .buttonStyle(Press())
        .disabled(!canEdit)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(item.title)
        .accessibilityValue(item.on ? "On" : "Off")
        .named(item.title)
    }
}

private struct NeedRow: View {
    let need: DeviceNeed
    @State private var confirmRemove: DeviceAction?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let actions = need.actions ?? []
        Panel {
            HStack(spacing: 12) {
                StateMark(state: need.state)
                BesideOrBelow(spacing: 12) {
                    Text(need.words)
                        .font(.control)
                        .foregroundStyle(look.text)
                        .fixedSize(horizontal: false, vertical: true)
                } second: {
                    if let to = need.signIn, let button = need.button {
                        PlainButton(words: button, name: "\(button), \(need.words)") { gateway.signIn(to) }
                            .accessibilityLabel("\(button), \(need.words)")
                            .disabled(gateway.devicesAreOld)
                    } else if !actions.isEmpty {
                        HStack(spacing: 8) {
                            ForEach(actions, id: \.self) { action in
                                PlainButton(words: action.label, name: "\(action.label), \(need.words)") {
                                    if action.danger == true {
                                        confirmRemove = action
                                    } else {
                                        gateway.deviceAction(action)
                                    }
                                }
                                .disabled(gateway.devicesAreOld)
                            }
                        }
                    }
                }
            }
        }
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
    }
}

private struct DeviceRow: View {
    let device: DeviceInfo
    let open: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: device.icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    NameAndDetail(
                        name: device.name,
                        tag: device.gateway ? "Gateway" : nil,
                        detail: device.you && device.mark == nil ? "This \(Platform.device)" : device.says,
                        isEmphasized: device.isShort && !gateway.devicesAreOld,
                        isFaint: gateway.devicesAreOld && !device.you)
                    if let mark = device.mark { StateMark(state: mark) }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named(device.name)
    }
}
