import SwiftUI

enum LookChoice: String, CaseIterable, Identifiable {
    case system
    case dark
    case light

    var id: String { rawValue }

    @MainActor var name: String {
        switch self {
        case .system: "Same as this \(Platform.device)"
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
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Settings", showSidebar: showSidebar) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    VStack(alignment: .leading, spacing: 10) {
                        Heading(words: "General")
                        Text("Look")
                            .font(.sans(Size.note, .semibold))
                            .foregroundStyle(look.quiet)
                        VStack(spacing: 2) {
                            ForEach(LookChoice.allCases) { one in
                                Choice(words: one.name, isOn: choice == one.rawValue) { choice = one.rawValue }
                            }
                        }
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Heading(words: "Devices")
                        VStack(spacing: 2) {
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
                    if let trouble {
                        Text(trouble).font(.control).foregroundStyle(look.quiet)
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Heading(words: "This \(Platform.device)")
                        Text(about)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                        PlainButton(words: "Unpair this \(Platform.device)", tint: look.failed) { unpairing = true }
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
                }
                .padding(16)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
        .onAppear {
            if Shot.asked?.screen == .devices { makeCode() }
        }
    }

    private func remove(_ device: DeviceInfo) {
        Task {
            do { try await gateway.ask(["ask": "remove_device", "device": device.id]) } catch {
                trouble = error.localizedDescription
            }
        }
    }

    private var about: String {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
        let name = gateway.gatewayName ?? "a gateway"
        return "meh \(version), paired with \(name). The app keeps no conversations, only its key and where your gateway is."
    }

    private func makeCode() {
        making = true
        Task {
            do { code = try await gateway.askObject(["ask": "new_code"]) } catch {
                trouble = error.localizedDescription
            }
            making = false
        }
    }
}

private struct Heading: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Text(words)
            .font(.pageTitle)
            .foregroundStyle(look.text)
            .accessibilityAddTraits(.isHeader)
    }
}

private struct Choice: View {
    let words: String
    let isOn: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack {
                Text(words).font(.control).foregroundStyle(look.text)
                Spacer()
                if isOn {
                    Image(systemName: "checkmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(look.text)
                }
            }
            .padding(.horizontal, 12)
            .frame(height: Size.row)
            .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(words)
        .named(words)
    }
}

private struct DeviceRow: View {
    let device: DeviceInfo
    let remove: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 14))
                .foregroundStyle(look.quiet)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(device.name).font(.control).foregroundStyle(look.text)
                Text(detail).font(.note).foregroundStyle(look.quiet)
            }
            Spacer(minLength: 0)
            if !device.you && !device.gateway {
                Button("Remove", action: remove)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .buttonStyle(.plain)
                    .frame(minHeight: Size.row)
                    .named("Remove \(device.name)")
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: Size.row + 8)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
    }

    private var symbol: String {
        switch device.kind {
        case "phone": "iphone"
        case "script": "terminal"
        case "app": "macwindow"
        default: "desktopcomputer"
        }
    }

    private var detail: String {
        var parts: [String] = []
        if device.you { parts.append("this \(Platform.device)") }
        if device.gateway { parts.append("the gateway") }
        if !device.you { parts.append(device.online ? "online" : "offline") }
        return parts.joined(separator: ", ")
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
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}
