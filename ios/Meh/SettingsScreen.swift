import SwiftUI

enum SettingsRoute: Hashable {
    case profiles
    case profile(String)
    case usage
    case devices
    case device(String)
    case speech
    case words
    case about
    case credits
    case licenses
}

struct SettingsScreen: View {
    let open: (SettingsRoute) -> Void
    @State private var unpairing = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var profileSummary: String {
        gateway.profiles.isEmpty ? "" : "\(gateway.profiles.count)"
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
    }

    private var whatUnpairingDoes: String {
        let name = gateway.gatewayName ?? "your gateway"
        switch gateway.standing {
        case .offline:
            return "It forgets \(name), which can't be reached, so remove this \(Platform.device) there too."
        case .suspended:
            return "It forgets \(name). This \(Platform.device) is suspended, so remove it there too."
        default:
            return "It forgets \(name), and the gateway forgets it."
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Settings") { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    RowGroup(title: "Gateway") {
                        HubRow(icon: "plug", title: "Profiles", value: profileSummary) { open(.profiles) }
                        HubRow(icon: "gauge", title: "Usage") { open(.usage) }
                        HubRow(icon: "laptop", title: "Devices", value: gateway.devicesSay) {
                            open(.devices)
                        }
                    }
                    RowGroup(title: "This \(Platform.device)") {
                        ThemeRow()
                        HubRow(icon: "mic", title: "Speech to text", value: gateway.speech.summary) {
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
                        "Unpair this \(Platform.device)? \(whatUnpairingDoes)",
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
                if gateway.manages {
                    IconButton(icon: "plus", name: "Add profile") { addingProfile = true }
                        .disabled(!canAdd)
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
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
            TopBar(title: "Devices", note: gateway.devicesSay, back: back) { EmptyView() }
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
                TopBar(title: device.name, note: gateway.devicesAreOld ? gateway.devicesSay : status(of: device), back: back) {
                    EmptyView()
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
                        RowGroup(title: "Details") {
                            FactRow(label: "Status", value: status(of: device))
                            FactRow(label: "Role", value: role(of: device))
                            if !device.system.isEmpty {
                                FactRow(label: "System", value: device.system)
                            }
                            if let graphics = device.graphics {
                                FactRow(label: "Graphics", value: graphics)
                            }
                            if !device.release.isEmpty {
                                FactRow(label: "Version", value: device.release)
                            }
                        }
                        if !device.agentFacts.isEmpty {
                            RowGroup(title: "Agents") {
                                ForEach(device.agentFacts, id: \.self) { agent in
                                    FactRow(label: agent.name, value: agent.says)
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
                        HubRow(icon: "book-open", title: "Names and words", value: wordSummary, action: openWords)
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

struct HubRow: View {
    let icon: String
    let title: String
    var value: String = ""
    let action: () -> Void
    @Environment(\.look) private var look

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
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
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

struct FactRow: View {
    let label: String
    let value: String
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            BesideOrBelow(spacing: 12, least: 8) {
                Text(label)
                    .font(.sans(Size.control, .medium))
                    .foregroundStyle(look.quiet)
            } second: {
                Text(value)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimitIfUsual()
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
                    BesideOrBelow(spacing: 14) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(profile.name)
                                .font(.sans(Size.control, .semibold))
                                .foregroundStyle(look.text)
                                .lineLimitIfUsual()
                            Text(profile.account)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .lineLimitIfUsual()
                        }
                        .multilineTextAlignment(.leading)
                    } second: {
                        if let group = profile.group {
                            Text(group)
                                .font(.note)
                                .foregroundStyle(look.quiet)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                        }
                    }
                    if profile.needsYou {
                        StateMark(state: .needsYou)
                    } else if profile.hasUpdate == true {
                        Icon(name: "arrow-up", size: 14)
                            .foregroundStyle(look.quiet)
                            .accessibilityLabel("Update available")
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .named(profile.name)
    }
}

private struct NeedRow: View {
    let need: DeviceNeed
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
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
                    }
                }
            }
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
                    VStack(alignment: .leading, spacing: 1) {
                        Text(device.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                            .lineLimitIfUsual()
                        Text(detail)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimitIfUsual()
                            .opacity(gateway.devicesAreOld && !device.you ? 0.6 : 1)
                    }
                    .multilineTextAlignment(.leading)
                    Spacer(minLength: 8)
                    if let mark = device.mark {
                        StateMark(state: mark)
                    } else if device.online, !gateway.devicesAreOld {
                        Circle()
                            .fill(look.open)
                            .frame(width: 8, height: 8)
                            .frame(width: 16, height: 16)
                            .accessibilityHidden(true)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named(device.name)
    }

    private var detail: String {
        if let reason = device.reason { return reason }
        if device.you { return "This \(Platform.device)" }
        return device.gateway ? "Gateway, \(device.state.prefix(1).lowercased() + device.state.dropFirst())" : device.state
    }
}
