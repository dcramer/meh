import SwiftUI

enum SettingsRoute: Hashable {
    case profiles
    case profile(String)
    case usage
    case devices
    case device(String)
    case speech
    case about
}

struct SettingsScreen: View {
    let open: (SettingsRoute) -> Void
    @State private var unpairing = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var needsAttention: [ProfileInfo] {
        gateway.profiles.filter { $0.needs != nil }
    }

    private var profileSummary: String {
        gateway.profiles.isEmpty ? "" : "\(gateway.profiles.count)"
    }

    private var deviceSummary: String {
        let total = gateway.devices.count
        guard total > 0 else { return "" }
        let online = gateway.devices.filter(\.online).count
        if online == total { return "\(total) online" }
        return "\(online) of \(total) online"
    }

    private var speechSummary: String {
        let speech = gateway.speech
        switch speech.model {
        case .getting(let percent): return "\(percent)%"
        case .waits: return "Waiting"
        case .failed: return "Failed"
        case .off: return "Off"
        case .here:
            if !speech.canPick { return "On" }
            return speech.engine == .apple ? "Apple" : "Nemotron"
        }
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Settings") { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if !needsAttention.isEmpty {
                        RowGroup(title: "Needs you") {
                            ForEach(needsAttention) { profile in
                                AttentionRow(profile: profile) {
                                    open(.profile(profile.id))
                                }
                            }
                        }
                    }
                    RowGroup(title: "Gateway") {
                        HubRow(
                            icon: "plug",
                            title: "Profiles",
                            value: profileSummary,
                            needsYou: !needsAttention.isEmpty
                        ) { open(.profiles) }
                        HubRow(icon: "gauge", title: "Usage") { open(.usage) }
                        HubRow(icon: "laptop", title: "Devices", value: deviceSummary) {
                            open(.devices)
                        }
                    }
                    RowGroup(title: "This \(Platform.device)") {
                        ThemeRow()
                        HubRow(icon: "mic", title: "Speech to text", value: speechSummary) {
                            open(.speech)
                        }
                        if gateway.lock.canChange { LockRow() }
                    }
                    VStack(spacing: 2) {
                        HubRow(icon: "meh-face", title: "About meh", value: version) {
                            open(.about)
                        }
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    if let trouble = gateway.trouble { FailedLine(words: trouble) }
                    Button { unpairing = true } label: {
                        Panel {
                            HStack(spacing: 14) {
                                Icon(name: "unplug")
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
                        "Unpair this \(Platform.device)? It forgets \(gateway.gatewayName ?? "your gateway"), and the gateway forgets it.",
                        isPresented: $unpairing,
                        titleVisibility: .visible
                    ) {
                        Button("Unpair this \(Platform.device)", role: .destructive) {
                            Task { try? await gateway.ask(["ask": "forget"]) }
                        }
                    }
                }
                .padding(.horizontal, column.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
        .onAppear { gateway.trouble = nil }
        .onDisappear { gateway.trouble = nil }
    }
}

struct ProfilesScreen: View {
    let back: () -> Void
    let openProfile: (String) -> Void
    @State private var addingProfile = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var canAdd: Bool {
        gateway.devices.contains { $0.worker && $0.online }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Profiles", back: back) {
                IconButton(icon: "plus", name: "Add profile") { addingProfile = true }
                    .disabled(!canAdd)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if gateway.profiles.isEmpty {
                        VStack(alignment: .leading, spacing: 14) {
                            Text("A profile is an agent and the account it uses.")
                                .font(.reading)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                            PlainButton(words: "Add profile") { addingProfile = true }
                                .disabled(!canAdd)
                        }
                    } else {
                        VStack(spacing: 2) {
                            ForEach(gateway.profiles) { profile in
                                ProfileRow(profile: profile) { openProfile(profile.id) }
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    }
                }
                .padding(.horizontal, column.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
        .sheet(isPresented: $addingProfile) {
            AddProfileSheet { added in openProfile(added) }
        }
    }
}

struct DevicesScreen: View {
    let back: () -> Void
    let openDevice: (String) -> Void
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var computers: [DeviceInfo] {
        gateway.devices.filter { $0.worker || $0.gateway }
    }

    private var clients: [DeviceInfo] {
        gateway.devices.filter { !$0.worker && !$0.gateway }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Devices", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if !computers.isEmpty {
                        RowGroup(title: "Computers") {
                            ForEach(computers) { device in
                                DeviceRow(device: device) { openDevice(device.id) }
                            }
                        }
                    }
                    if !clients.isEmpty {
                        RowGroup(title: "Clients") {
                            ForEach(clients) { device in
                                DeviceRow(device: device) { openDevice(device.id) }
                            }
                        }
                    }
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

struct DeviceScreen: View {
    let id: String
    let back: () -> Void
    let openThread: (String) -> Void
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
                TopBar(title: device.name, note: status(of: device), back: back) {
                    EmptyView()
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 24) {
                        if device.worker, let load {
                            DeviceLoadSection(load: load, openThread: openThread)
                        }
                        RowGroup(title: "Details") {
                            FactRow(label: "Status", value: status(of: device))
                            FactRow(label: "Role", value: role(of: device))
                            if !device.system.isEmpty {
                                FactRow(label: "System", value: device.system)
                            }
                            if !device.release.isEmpty {
                                FactRow(label: "Version", value: device.release)
                            }
                        }
                        if !device.agents.isEmpty || !device.installingAgents.isEmpty {
                            RowGroup(title: "Agents") {
                                ForEach(device.agents, id: \.self) { agent in
                                    FactRow(label: agent, value: "Installed")
                                }
                                ForEach(device.installingAgents, id: \.self) { agent in
                                    FactRow(label: agent, value: "Installing")
                                }
                            }
                        }
                        if let tags = device.tags, !tags.isEmpty {
                            RowGroup(title: "Tags") {
                                ForEach(tags, id: \.self) { tag in
                                    Panel { Text(tag).font(.code).foregroundStyle(look.text) }
                                }
                            }
                        }
                        if device.worker, let cleaned = load?.cleaned {
                            DeviceCleanedSection(cleaned: cleaned, openThread: openThread)
                        }
                    }
                    .padding(.horizontal, column.margin)
                    .padding(.vertical, Layout.margin)
                    .frame(maxWidth: Layout.form, alignment: .leading)
                    .frame(maxWidth: .infinity)
                }
            } else {
                TopBar(title: "Device", back: back) { EmptyView() }
                Spacer()
            }
        }
        .background(look.ink)
        .task(id: id) {
            while !Task.isCancelled {
                gateway.tell(["ask": "device_load", "device": id])
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .onDisappear { gateway.tell(["ask": "device_load", "device": NSNull()]) }
    }

    private func status(of device: DeviceInfo) -> String {
        if device.you { return "This \(Platform.device)" }
        return device.state
    }

    private func role(of device: DeviceInfo) -> String {
        if device.gateway && device.worker { return "Gateway and worker" }
        if device.gateway { return "Gateway" }
        if device.worker { return "Worker" }
        return "Client"
    }
}

struct SpeechScreen: View {
    let back: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Speech to text", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    VStack(spacing: 2) {
                        SpeechRow()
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

struct AboutScreen: View {
    let back: () -> Void
    @Environment(\.column) private var column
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
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    Panel {
                        Text("The app keeps no conversations, only its key and where your gateway is.")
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

private struct HubRow: View {
    let icon: String
    let title: String
    var value: String = ""
    var needsYou = false
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    Text(title)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                    Spacer(minLength: 8)
                    if needsYou {
                        StateMark(state: .needsYou)
                    }
                    if !value.isEmpty {
                        Text(value)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Icon(name: "chevron-left", size: 14)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(title)
        .accessibilityValue(value)
        .named(title)
    }
}

private struct AttentionRow: View {
    let profile: ProfileInfo
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Panel {
                HStack(spacing: 14) {
                    StateMark(state: .needsYou)
                        .frame(width: 24)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(profile.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                        Text(profile.needs ?? "")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    Icon(name: "chevron-left", size: 14)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named("\(profile.name), \(profile.needs ?? "")")
    }
}

private struct FactRow: View {
    let label: String
    let value: String
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            HStack(spacing: 12) {
                Text(label)
                    .font(.sans(Size.control, .medium))
                    .foregroundStyle(look.quiet)
                Spacer(minLength: 8)
                Text(value)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .accessibilityElement(children: .combine)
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
                    VStack(alignment: .leading, spacing: 1) {
                        Text(profile.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                        Text(profile.account)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if let group = profile.group {
                        Text(group)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    }
                    if profile.needs != nil {
                        StateMark(state: .needsYou)
                    }
                    Icon(name: "chevron-left", size: 14)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
        }
        .buttonStyle(Press())
        .named(profile.name)
    }
}

private struct DeviceRow: View {
    let device: DeviceInfo
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: device.icon)
                        .foregroundStyle(look.quiet)
                        .frame(width: 24)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(device.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                        Text(detail)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    if device.needsYou == true {
                        StateMark(state: .needsYou)
                    } else if device.online {
                        Circle()
                            .fill(look.open)
                            .frame(width: 8, height: 8)
                            .accessibilityHidden(true)
                    }
                    Icon(name: "chevron-left", size: 14)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named(device.name)
    }

    private var detail: String {
        if device.you { return "This \(Platform.device)" }
        return device.gateway ? "Gateway, \(device.state.lowercased())" : device.state
    }
}
