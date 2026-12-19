import SwiftUI

enum LookChoice: String, CaseIterable, Identifiable {
    case system
    case light
    case dark

    var id: String { rawValue }

    var name: String {
        switch self {
        case .system: "System"
        case .dark: "Dark"
        case .light: "Light"
        }
    }

    var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .dark: .dark
        case .light: .light
        }
    }
}

struct SettingsScreen: View {
    let showSidebar: () -> Void
    @AppStorage("look") private var choice = LookChoice.system.rawValue
    @State private var code: [String: Any]?
    @State private var making = false
    @State private var removing: DeviceInfo?
    @State private var unpairing = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Settings", showSidebar: showSidebar) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    RowGroup(title: "This app") {
                        Panel {
                            HStack(spacing: 16) {
                                Text("Theme")
                                    .font(.sans(Size.control, .medium))
                                    .foregroundStyle(look.text)
                                Spacer(minLength: 0)
                                Segments(choices: LookChoice.allCases.map { ($0.rawValue, $0.name) }, chosen: $choice)
                            }
                        }
                        SpeechRow()
                    }
                    VStack(alignment: .leading, spacing: 12) {
                        RowGroup(title: "Devices") {
                            ForEach(gateway.devices) { device in
                                DeviceRow(device: device) { removing = device }
                                    .confirmationDialog(
                                        "Remove \(device.name)? It's cut off at once and for good. To let it back in, pair it again.",
                                        isPresented: Binding(
                                            get: { removing?.id == device.id }, set: { if !$0 { removing = nil } }),
                                        titleVisibility: .visible
                                    ) {
                                        Button("Remove \(device.name)", role: .destructive) { remove(device) }
                                    }
                            }
                        }
                        if let code {
                            CodeCard(code: code)
                        } else {
                            PlainButton(words: making ? "Making a code" : "Add device") { makeCode() }
                                .disabled(making)
                        }
                    }
                    if let trouble = gateway.trouble { FailedLine(words: trouble) }
                    RowGroup(title: "This \(Platform.device)") {
                        Panel {
                            VStack(alignment: .leading, spacing: 12) {
                                Text(about)
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                                    .fixedSize(horizontal: false, vertical: true)
                                PlainButton(words: "Unpair this \(Platform.device)") { unpairing = true }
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
                            .padding(.vertical, 6)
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
        .onAppear {
            gateway.trouble = nil
            if Shot.asked?.screen == .devices { makeCode() }
        }
        .onDisappear { gateway.trouble = nil }
    }

    private func remove(_ device: DeviceInfo) {
        gateway.trouble = nil
        gateway.tell(["ask": "remove_device", "device": device.id])
    }

    private var about: String {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
        let name = gateway.gatewayName ?? "a gateway"
        return "meh \(version), paired with \(name). The app keeps no conversations, only its key and where your gateway is."
    }

    private func makeCode() {
        making = true
        gateway.trouble = nil
        Task {
            do { code = try await gateway.askObject(["ask": "new_code"]) } catch {
                gateway.trouble = error.localizedDescription
            }
            making = false
        }
    }
}

private struct DeviceRow: View {
    let device: DeviceInfo
    let remove: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            HStack(spacing: 16) {
                Icon(name: device.icon)
                    .foregroundStyle(look.quiet)
                    .frame(width: 20)
                VStack(alignment: .leading, spacing: 1) {
                    Text(device.name).font(.sans(Size.control, .semibold)).foregroundStyle(look.text)
                    Text(detail).font(.control).foregroundStyle(look.quiet)
                }
                Spacer(minLength: 0)
                if !device.you && !device.gateway {
                    PlainButton(words: "Remove", name: "Remove \(device.name)", action: remove)
                }
            }
        }
    }

    private var detail: String {
        if device.you { return "This \(Platform.device)" }
        let standing = device.online ? "online" : "offline"
        return device.gateway ? "Gateway, \(standing)" : standing.capitalized
    }
}

private struct CodeCard: View {
    let code: [String: Any]
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(code["code"] as? String ?? "")
                .font(.mono(28, .semibold))
                .kerning(4)
                .foregroundStyle(look.text)
                .textSelection(.enabled)
                .named("Code")
            Text("Type it on the other device, or paste the link. It works once, for 10 minutes.")
                .font(.control)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            if let link = code["link"] as? String {
                HStack {
                    Text(link)
                        .font(.code)
                        .foregroundStyle(look.code)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 8)
                    PlainButton(words: "Copy link") { UIPasteboard.general.string = link }
                }
            }
        }
        .padding(14)
        .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.popup))
    }
}
