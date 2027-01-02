import SwiftUI

struct ProfileScreen: View {
    let id: String
    let back: () -> Void
    @State private var renaming = false
    @State private var namingGroup = false
    @State private var addingEnv = false
    @State private var editingEnv: ProfileEnvVar?
    @State private var removing = false
    @State private var signInDevice: String?
    @State private var signingInAgain = false
    @State private var pickingModels = false
    @State private var isAskingAgent = false
    @State private var trouble: String?
    @State private var envTrouble: String?
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var profile: ProfileInfo? {
        gateway.profiles.first { $0.id == id }
    }

    var body: some View {
        VStack(spacing: 0) {
            if let profile {
                TopBar(
                    title: profile.name,
                    note: profile.account,
                    back: back
                ) {
                    if gateway.manages {
                        Menu {
                            Button("Rename") {
                                renaming = true
                            }
                            if profile.key != nil && !profile.isOauthProvider {
                                Button("Replace key…") { signingInAgain = true }
                            }
                            if profile.canSignInAgain {
                                Button("Sign in again") { signingInAgain = true }
                            }
                            Divider()
                            Button("Remove…", role: .destructive) { removing = true }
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
                ScrollView {
                    VStack(alignment: .leading, spacing: 28) {
                        if let needs = profile.needs {
                            Panel {
                                HStack(spacing: 12) {
                                    StateMark(state: .needsYou)
                                    BesideOrBelow(spacing: 12) {
                                        Text(needs)
                                            .font(.sans(Size.control, .medium))
                                            .foregroundStyle(look.text)
                                    } second: {
                                        if let button = profile.signInButton {
                                            PlainButton(words: button) {
                                                signInDevice = profile.signInOn
                                                signingInAgain = true
                                            }
                                        }
                                    }
                                }
                            }
                            .outlinedGroup()
                        } else if profile.lacksAModel, profile.key != nil {
                            Panel {
                                HStack(spacing: 12) {
                                    StateMark(state: .needsYou)
                                    BesideOrBelow(spacing: 12) {
                                        Text("No model selected")
                                            .font(.sans(Size.control, .medium))
                                            .foregroundStyle(look.text)
                                    } second: {
                                        if gateway.manages {
                                            PlainButton(words: "Choose models") { pickingModels = true }
                                        }
                                    }
                                }
                            }
                            .outlinedGroup()
                        }
                        let used = gateway.usage?.profiles.first { $0.id == id }
                        let pace = used?.windows.isEmpty == false ? used?.note : nil
                        if let key = profile.key { KeyLimits(key: key, pace: pace) }
                        if let limits = profile.limits { LimitsGroup(limits: limits, pace: pace) }
                        if let used, let period = gateway.usage?.period {
                            UsedByDay(period: period, says: used.says, days: used.days)
                        }
                        if gateway.manages || !profile.devices.isEmpty || profile.agentUpdate != nil {
                            RowGroup(title: "Setup") { setup(of: profile) }
                        }
                        if gateway.manages || !profile.env.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                RowGroup(title: "Environment") { environmentRows(of: profile) }
                                Text("Passed to the agent on every device. Not for secrets.")
                                    .font(.sans(Size.note))
                                    .foregroundStyle(look.quiet)
                                    .padding(.horizontal, 4)
                                if let envTrouble { FailedLine(words: envTrouble) }
                            }
                        }
                        if let key = profile.key { KeySections(key: key, name: profile.name) }
                        if let trouble { FailedLine(words: trouble) }
                    }
                    .settingsPage(in: column)
                }
                .sheet(isPresented: $pickingModels) {
                    if let key = profile.key {
                        KeyModelsSheet(key: key, name: profile.name) { pickingModels = false }.coversToasts()
                    }
                }
                .sheet(isPresented: $renaming) {
                    NameDialog(title: "Rename profile", action: "Rename", label: "Name", initial: profile.name) {
                        gateway.tell(["ask": "rename_profile", "profile": id, "name": $0])
                    }
                }
                .sheet(isPresented: $namingGroup) {
                    NameDialog(title: "New group", action: "Save", label: "Group name", change: setGroup)
                }
                .sheet(isPresented: $addingEnv) {
                    EnvDialog(variable: nil, save: setEnv, paste: pasteEnv)
                }
                .sheet(item: $editingEnv) { variable in
                    EnvDialog(variable: variable, save: setEnv)
                }
                .sheet(isPresented: $removing) {
                    ConfirmAction(
                        title: "Remove \(profile.name)?", button: "Remove profile", says: profile.removeSummary, removes: true
                    ) {
                        gateway.tell(["ask": "remove_profile", "profile": id])
                        back()
                    }
                }
                .sheet(
                    isPresented: Binding(
                        get: { signInDevice != nil || signingInAgain },
                        set: {
                            if !$0 {
                                signInDevice = nil
                                signingInAgain = false
                            }
                        }
                    )
                ) {
                    let chosen = signInDevice ?? profile.signInOn
                    AddProfileSheet(
                        existing: profile,
                        initialDevice: chosen,
                        onDone: { _ in
                            signInDevice = nil
                            signingInAgain = false
                        }
                    )
                    .coversToasts()
                }
            } else {
                TopBar(title: "Profile", back: back) { EmptyView() }
                Spacer()
            }
        }
        .background(look.ink)
        .modifier(FollowsUsage(by: "profile"))
    }

    private func setGroup(_ group: String?) {
        var ask: [String: Any] = ["ask": "group_profile", "profile": id]
        if let group { ask["group"] = group }
        gateway.tell(ask)
    }

    private func setEnv(name: String, value: String?) {
        envTrouble = nil
        Task {
            do {
                var ask: [String: Any] = ["ask": "set_profile_env", "profile": id, "name": name]
                if let value { ask["value"] = value }
                _ = try await gateway.ask(ask)
            } catch {
                envTrouble = error.localizedDescription
            }
        }
    }

    private func pasteEnv(_ text: String) async -> PastedEnv? {
        let said = try? await gateway.askObject(["ask": "paste_profile_env", "profile": id, "text": text])
        if let variable = said?["variable"] as? [String: String], let name = variable["name"], let value = variable["value"] {
            return .one(name: name, value: value)
        }
        guard let added = said?["added"] as? [String: Any] else { return nil }
        envTrouble = added["refused"] as? String
        return .several
    }

    @ViewBuilder
    private func environmentRows(of profile: ProfileInfo) -> some View {
        ForEach(profile.env) { entry in
            Panel(isSlim: true) {
                HStack(spacing: 12) {
                    Button {
                        editingEnv = entry
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(entry.name)
                                .font(.code)
                                .foregroundStyle(look.text)
                                .lineLimit(1)
                            Text(entry.value.isEmpty ? "\"\"" : entry.value)
                                .font(.sans(Size.note))
                                .foregroundStyle(look.quiet)
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(Press())
                    .disabled(!gateway.manages)
                    if gateway.manages {
                        Button {
                            setEnv(name: entry.name, value: nil)
                        } label: {
                            Icon(name: "x", size: 14)
                                .foregroundStyle(look.quiet)
                                .frame(width: Size.row, height: Size.row)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(Press())
                        .accessibilityLabel("Remove \(entry.name)")
                        .named("Remove \(entry.name)")
                    }
                }
            }
        }
        if gateway.manages {
            Button {
                addingEnv = true
            } label: {
                Panel(isSlim: true) {
                    HStack(spacing: 8) {
                        Icon(name: "plus", size: 14)
                            .foregroundStyle(look.quiet)
                        Text("Add variable")
                            .font(.sans(Size.control, .medium))
                            .foregroundStyle(look.text)
                        Spacer(minLength: 0)
                    }
                }
            }
            .buttonStyle(Press())
            .named("Add variable")
        }
    }

    @ViewBuilder
    private func setup(of profile: ProfileInfo) -> some View {
        if gateway.manages { groupRow(profile) }
        if !profile.devices.isEmpty {
            FoldingRow(label: "Devices", value: profile.devicesSay) {
                ForEach(profile.devices) { device in
                    ProfileDeviceRow(device: device) { signInDevice = device.id }
                }
            }
        }
        if let update = profile.agentUpdate {
            if update.checked.isEmpty, update.action == nil, update.behind.isEmpty {
                Panel(isSlim: true) { LabelAndValue(label: update.name, value: update.title) }
                    .accessibilityElement(children: .combine)
            } else {
                FoldingRow(label: update.name, value: update.title, isOpen: !update.behind.isEmpty) {
                    AgentUpdateRows(harness: profile.harness, update: update, isAsking: $isAskingAgent, trouble: $trouble)
                }
            }
        }
    }

    private func groupRow(_ profile: ProfileInfo) -> some View {
        Panel(isSlim: true) {
            HStack(spacing: 16) {
                Text("Group")
                    .font(.sans(Size.control, .medium))
                    .foregroundStyle(look.text)
                Spacer(minLength: 0)
                Menu {
                    groupChoice("None", nil, isOn: profile.group == nil)
                    ForEach(gateway.groups, id: \.self) { group in
                        groupChoice(group, group, isOn: profile.group == group)
                    }
                    Divider()
                    Button("New group…") {
                        namingGroup = true
                    }
                } label: {
                    MenuLabel(words: profile.group ?? "None")
                }
                .menuIndicator(.hidden)
                .menuStyle(.button)
                .buttonStyle(Press())
                .named("Group")
            }
        }
    }

    private func groupChoice(_ words: String, _ group: String?, isOn: Bool) -> some View {
        Button {
            setGroup(group)
        } label: {
            if isOn { Label(words, systemImage: "checkmark") } else { Text(words) }
        }
    }
}

private struct LabelAndValue: View {
    let label: String
    let value: String
    @Environment(\.look) private var look

    var body: some View {
        BesideOrBelow(spacing: 12) {
            Text(label)
                .font(.sans(Size.control, .medium))
                .foregroundStyle(look.text)
        } second: {
            Text(value)
                .font(.control)
                .foregroundStyle(look.quiet)
        }
        .multilineTextAlignment(.leading)
    }
}

private struct FoldingRow<Rows: View>: View {
    let label: String
    let value: String
    @State private var isOpen: Bool
    @ViewBuilder let rows: Rows
    @Environment(\.look) private var look

    init(label: String, value: String, isOpen: Bool = false, @ViewBuilder rows: () -> Rows) {
        self.label = label
        self.value = value
        _isOpen = State(initialValue: isOpen)
        self.rows = rows()
    }

    var body: some View {
        Button { isOpen.toggle() } label: {
            Panel(isSlim: true) {
                HStack(spacing: 6) {
                    LabelAndValue(label: label, value: value)
                    Icon(name: "chevron-down", size: 12)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(isOpen ? 180 : 0))
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(label)
        .accessibilityValue("\(value), \(isOpen ? "expanded" : "collapsed")")
        .named(label)
        if isOpen { rows }
    }
}

private struct ProfileDeviceRow: View {
    let device: ProfileDevice
    let signIn: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            HStack(spacing: 14) {
                Icon(name: device.icon)
                    .foregroundStyle(look.quiet)
                    .frame(width: 20)
                BesideOrBelow(spacing: 14) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(device.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                        Text(device.detail)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
                } second: {
                    if device.signedIn {
                        Icon(name: "check").foregroundStyle(look.open)
                    } else if device.canSignIn {
                        PlainButton(words: "Sign in", name: "Sign in on \(device.name)", action: signIn)
                    }
                }
            }
        }
    }
}

private struct AgentUpdateRows: View {
    let harness: String
    let update: AgentUpdateInfo
    @Binding var isAsking: Bool
    @Binding var trouble: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if !update.checked.isEmpty || update.action != nil {
            Panel {
                BesideOrBelow(spacing: 12) {
                    Text(update.checked)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                } second: {
                    if let action = update.action {
                        HStack(spacing: 8) {
                            if isAsking { ProgressView().controlSize(.small) }
                            PlainButton(words: action == .update ? "Update now" : "Check now") { ask(action) }
                                .disabled(isAsking)
                        }
                    }
                }
            }
        }
        ForEach(update.behind) { behind in
            Panel {
                BesideOrBelow(spacing: 12) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(behind.name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                        if !behind.words.isEmpty {
                            Text(behind.words)
                                .font(.control)
                                .foregroundStyle(behind.wentWrong ? look.failed : look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                } second: {
                    if !behind.version.isEmpty {
                        Text(behind.version)
                            .font(.code)
                            .foregroundStyle(look.quiet)
                    }
                }
            }
        }
    }

    private func ask(_ action: AgentUpdateAction) {
        guard !isAsking else { return }
        isAsking = true
        trouble = nil
        Task {
            do {
                try await gateway.ask(["ask": action == .update ? "update_agent" : "check_agent", "harness": harness])
            } catch {
                trouble = error.localizedDescription
            }
            isAsking = false
        }
    }
}

private struct FoundAccount: Identifiable {
    let id: Int
    let harness: String
    let account: [String: Any]
    let icon: String
    let name: String
    let detail: String
}

private enum SignInStep: Equatable {
    case choose
    case installing(SignInMethod)
    case oauth
    case chatgpt(url: String?)
    case keys
    case key
    case provider
    case providerOAuth
    case models(ofProfile: String)
    case cloud
    case checking
}

private struct MenuLabel: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Text(words).font(.control)
            Icon(name: "chevron-down", size: 12)
        }
        .foregroundStyle(look.quiet)
        .holdsText()
        .contentShape(Rectangle())
    }
}

struct AddProfileSheet: View {
    let existing: ProfileInfo?
    let initialDevice: String?
    let habitat: String?
    let onDone: (String) -> Void

    @State private var deviceId: String = ""
    @State private var harness: String = ""
    @State private var group: String?
    @State private var step: SignInStep = .choose
    @State private var foundAccounts: [FoundAccount] = []
    @State private var code = ""
    @State private var picked: KeyChoice?
    @State private var pickedOAuth: OAuthProviderChoice?
    @State private var providerOAuthStarted = false
    @State private var apiKey = ""
    @State private var keyName = ""
    @State private var keyAgents: Set<String> = []
    @State private var cloudProject = ""
    @State private var cloudLocation = "global"
    @State private var callbackUrl = ""
    @State private var busy = false
    @State private var trouble: String?
    @State private var isDone = false
    @State private var afterKey: SignInStep?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    init(
        existing: ProfileInfo? = nil, initialDevice: String? = nil, habitat: String? = nil,
        onDone: @escaping (String) -> Void
    ) {
        self.existing = existing
        self.initialDevice = initialDevice
        self.habitat = habitat
        self.onDone = onDone
    }

    private var onlineWorkers: [DeviceInfo] {
        gateway.devices.filter { $0.worker && $0.isOnline }
    }

    private var currentDevice: DeviceInfo? {
        onlineWorkers.first { $0.id == deviceId } ?? onlineWorkers.first
    }

    private var currentAgent: AgentChoice? {
        gateway.agentChoices.first { $0.harness == harness }
    }

    private var keyChoice: KeyChoice? {
        if let picked { return picked }
        let provider = existing?.provider
        return gateway.billingOptions?.keys.first { provider == nil ? $0.harness == harness : $0.id == provider }
    }

    private var plans: [PlanChoice] {
        let all = gateway.billingOptions?.plans ?? []
        guard let existing else { return all }
        return all.filter { $0.harness == existing.harness }
    }

    private var itsMakersKey: KeyChoice? {
        guard let existing else { return nil }
        return gateway.billingOptions?.keys.first { $0.harness == existing.harness }
    }

    private var newKey: ProfileInfo? {
        guard case .models(let added) = step else { return nil }
        return gateway.profiles.first { $0.same.contains(added) }
    }

    private var title: String {
        switch step {
        case .choose:
            existing == nil ? "Add profile" : "Sign in to \(existing?.name ?? "profile")"
        case .installing:
            "Installing \(currentAgent?.name ?? "agent")"
        case .oauth where gateway.agentSignIn?.stage == "installing":
            "Installing \(currentAgent?.name ?? "agent")"
        case .oauth:
            "Sign in on \(currentDevice?.name ?? "device")"
        case .chatgpt:
            "Sign in to ChatGPT"
        case .keys:
            "Add an API key"
        case .key, .provider:
            if let existing { "Replace key for \(existing.name)" } else { keyChoice?.title ?? "Add an API key" }
        case .providerOAuth:
            "Sign in to \(pickedOAuth?.name ?? existing?.name ?? "provider")"
        case .models:
            newKey.map { "Models in \($0.name)" } ?? "Models"
        case .cloud:
            "Use a Google Cloud project"
        case .checking:
            "Checking sign-in"
        }
    }

    var body: some View {
        NavigationStack {
            Group {
                if let key = newKey?.key {
                    KeyModelsList(key: key)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 20) {
                            if let trouble {
                                FailedLine(words: trouble).named("Trouble")
                            }
                            content
                        }
                        .padding(.horizontal, Layout.margin)
                        .padding(.vertical, Layout.margin)
                        .frame(maxWidth: Layout.narrow, alignment: .leading)
                        .frame(maxWidth: .infinity)
                    }
                    .scrollDismissesKeyboard(.interactively)
                }
            }
            .background(look.ink.ignoresSafeArea())
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if case .models = step {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { finishSuccess(profileId: newKey?.id) }
                    }
                } else {
                    ToolbarItem(placement: .cancellationAction) {
                        if step == .choose || existing != nil {
                            Button("Cancel") { dismiss() }
                        } else {
                            Button("Back") { goBack() }
                        }
                    }
                }
            }
        }
        .tint(look.text)
        .onAppear { startUp() }
        .onDisappear {
            endOAuth()
            if case .models = step, !isDone { gateway.tell(["ask": "look_at_key", "key": NSNull()]) }
        }
        .task(id: currentDevice?.id) { await loadAccounts(on: currentDevice?.id) }
        .onChange(of: gateway.devices.map(\.agents)) {
            if case .installing(let method) = step,
               let device = currentDevice,
               device.agents.contains(harness)
            {
                beginAfterInstall(method)
            }
        }
        .onChange(of: apiKey) {
            guard apiKey.isEmpty, let next = afterKey else { return }
            afterKey = nil
            step = next
        }
        .onChange(of: gateway.agentSignIn) { _, its in
            if case .oauth = step, let its { hearOAuth(its) }
        }
        .onChange(of: gateway.providerSignIn) { _, its in
            if case .providerOAuth = step, let its { hearProviderOAuth(its) }
        }
        .onChange(of: gateway.chatGptCallback) { _, back in
            if case .chatgpt = step, let back {
                gateway.chatGptCallback = nil
                finishChatGpt(back: back)
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .choose:
            chooseView
        case .installing:
            installingView
        case .oauth:
            oauthView(gateway.agentSignIn)
        case .chatgpt(let url):
            chatGptView(url: url)
        case .keys:
            keysView
        case .key:
            keyView
        case .provider:
            providerView
        case .providerOAuth:
            providerOAuthView
        case .models:
            waiting("Loading models")
        case .cloud:
            cloudView
        case .checking:
            waiting("Checking who's signed in…")
        }
    }

    private func waiting(_ words: String) -> some View {
        HStack(spacing: 12) {
            ProgressView()
            Text(words)
                .font(.control)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var installingView: some View {
        waiting("Installing \(currentAgent?.name ?? "agent") on \(currentDevice?.name ?? "device"). This can take a minute.")
    }

    @ViewBuilder
    private var chooseView: some View {
        if onlineWorkers.isEmpty {
            Text("None of your devices are online, so there's nowhere to sign in.")
                .font(.reading)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            RowGroup(title: "Device") {
                Panel {
                    HStack(spacing: 12) {
                        if let device = currentDevice {
                            Icon(name: device.icon)
                                .foregroundStyle(look.quiet)
                                .frame(width: 20)
                            Text(device.name)
                                .font(.sans(Size.control, .semibold))
                                .foregroundStyle(look.text)
                        }
                        Spacer(minLength: 0)
                        if onlineWorkers.count > 1 {
                            Menu {
                                ForEach(onlineWorkers) { device in
                                    Button {
                                        deviceId = device.id
                                    } label: {
                                        if device.id == deviceId {
                                            Label(device.name, systemImage: "checkmark")
                                        } else {
                                            Text(device.name)
                                        }
                                    }
                                }
                            } label: {
                                MenuLabel(words: "Switch")
                            }
                            .menuStyle(.button)
                            .buttonStyle(Press())
                            .named("Switch device")
                        }
                    }
                }
            }
            RowGroup(title: "Plan or key") {
                ForEach(foundAccounts) { found in
                    wayRow(icon: found.icon, name: found.name, detail: found.detail) { pickFound(found) }
                }
                ForEach(plans, id: \.name) { plan in
                    wayRow(icon: plan.icon, name: plan.name, detail: plan.detail) {
                        harness = plan.harness
                        pickWay(plan.method)
                    }
                }
                if existing == nil {
                    ForEach(gateway.billingOptions?.oauthProviders ?? []) { provider in
                        wayRow(icon: provider.icon, name: provider.name, detail: "Sign in in your browser") {
                            pickOAuthProvider(provider)
                        }
                    }
                }
                if let key = itsMakersKey {
                    wayRow(icon: "key", name: "API key", detail: key.name) { pickKey(key) }
                } else if existing == nil, let whose = gateway.billingOptions?.keyNames {
                    wayRow(icon: "key", name: "API key", detail: whose) {
                        trouble = nil
                        step = .keys
                    }
                }
            }
            if !gateway.groups.isEmpty {
                RowGroup(title: "Group") {
                    Panel {
                        HStack {
                            Text("Group")
                                .font(.sans(Size.control, .medium))
                                .foregroundStyle(look.text)
                            Spacer(minLength: 0)
                            Menu {
                                Button("None") { group = nil }
                                ForEach(gateway.groups, id: \.self) { one in
                                    Button(one) { group = one }
                                }
                            } label: {
                                MenuLabel(words: group ?? "None")
                            }
                            .menuStyle(.button)
                            .buttonStyle(Press())
                        }
                    }
                }
            }
        }
    }

    private func wayRow(icon: String, name: String, detail: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Panel {
                HStack(spacing: 14) {
                    Icon(name: icon)
                        .foregroundStyle(look.code)
                        .frame(width: 24)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name)
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                        if !detail.isEmpty {
                            Text(detail)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer(minLength: 0)
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .named(name)
    }

    @ViewBuilder
    private func oauthView(_ state: AgentSignInState?) -> some View {
        let site = currentAgent?.siteName ?? "the provider"
        VStack(alignment: .leading, spacing: 18) {
            switch state?.stage ?? "starting" {
            case "installing":
                installingView
            case "starting":
                waiting("Loading the sign-in page…")
            case "open":
                if let deviceCode = state?.code, let urlString = state?.url, let url = URL(string: urlString) {
                    Text("Sign in on \(site)'s page in Safari, and enter this code there.")
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                    Panel {
                        BesideOrBelow(spacing: 8) {
                            Text(deviceCode)
                                .font(.mono(Size.title, .semibold))
                                .kerning(3)
                                .foregroundStyle(look.text)
                                .textSelection(.enabled)
                        } second: {
                            PlainButton(words: "Copy code") { UIPasteboard.general.string = deviceCode }
                        }
                    }
                    .outlinedGroup()
                    MainButton(words: "Open \(site) sign-in page") { openURL(url) }
                    waiting("Waiting for you to sign in…")
                } else if let urlString = state?.url, let url = URL(string: urlString) {
                    Text("Sign in on \(site)'s page in Safari, then paste the code or callback URL back here.")
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                    MainButton(words: "Open \(site) sign-in page") { openURL(url) }
                    Field(words: "Code or callback URL", text: $code, prompt: "Paste code or URL")
                    MainButton(words: busy ? "Sending" : "Continue", busy: busy) {
                        sendOAuthCode()
                    }
                    .disabled(code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
                }
            case "checking":
                waiting("Checking the code…")
            default:
                waiting("Finishing sign-in…")
            }
        }
    }

    @ViewBuilder
    private func chatGptView(url: String?) -> some View {
        if let url, let link = URL(string: url) {
            browserSignInView(site: "ChatGPT", url: link) { finishChatGpt(back: $0) }
        } else {
            waiting("Opening ChatGPT sign-in…")
        }
    }

    private func browserSignInView(site: String, url: URL, submit: @escaping (String) -> Void) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Sign in on \(site) in Safari. If Safari doesn't redirect back automatically, paste the final URL below.")
                .font(.reading)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            MainButton(words: "Open \(site) sign-in page") { openURL(url) }
            Field(words: "Callback URL", text: $callbackUrl, prompt: "http://127.0.0.1:…")
            MainButton(words: busy ? "Checking" : "Continue", busy: busy) {
                submit(callbackUrl.trimmingCharacters(in: .whitespacesAndNewlines))
            }
            .disabled(callbackUrl.isBlank || busy)
        }
    }

    private var keysView: some View {
        VStack(spacing: 1) {
            ForEach(gateway.billingOptions?.keys ?? []) { key in
                wayRow(icon: key.icon, name: key.name, detail: key.says) { pickKey(key) }
            }
        }
        .outlinedGroup()
    }

    private var keyView: some View {
        VStack(alignment: .leading, spacing: 16) {
            keyField
            Text("Your gateway keeps it for all your devices. It can't be read back.")
                .font(.note)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            MainButton(words: busy ? "Checking key" : existing == nil ? "Add" : "Replace key", busy: busy) { submitKey() }
                .disabled(apiKey.isBlank || busy)
        }
    }

    private var providerView: some View {
        let choice = existing == nil ? keyChoice : nil
        let needsAName = choice?.needsAName ?? false
        let lacks = apiKey.isBlank || (needsAName && keyName.isBlank) || (choice != nil && keyAgents.isEmpty)
        return VStack(alignment: .leading, spacing: 16) {
            if needsAName { Field(words: "Name", text: $keyName, prompt: "Such as Work") }
            keyField
            Text(
                choice == nil
                    ? "Your agents use it from their next turn, and your gateway deletes the old one."
                    : "Your gateway keeps it for all your devices. It can't be read back."
            )
            .font(.note)
            .foregroundStyle(look.quiet)
            .fixedSize(horizontal: false, vertical: true)
            if let choice {
                RowGroup(title: "Agents that may use it") {
                    ForEach(choice.agents) { agent in
                        AgentRow(icon: agent.icon, name: agent.name, isOn: keyAgents.contains(agent.harness)) {
                            keyAgents.formSymmetricDifference([agent.harness])
                        }
                    }
                }
            }
            MainButton(words: busy ? "Checking key" : choice == nil ? "Replace key" : "Next", busy: busy) { submitProvider() }
                .disabled(lacks || busy)
        }
    }

    @ViewBuilder
    private var providerOAuthView: some View {
        let site = pickedOAuth?.name ?? existing?.name ?? "the provider"
        if providerOAuthStarted {
            let state = gateway.providerSignIn
            VStack(alignment: .leading, spacing: 18) {
                switch state?.stage ?? "starting" {
                case "starting":
                    waiting("Loading the sign-in page…")
                case "waiting":
                    if let url = state?.url.flatMap(URL.init(string:)), state?.code == nil {
                        browserSignInView(site: site, url: url) { finishProviderOAuth(back: $0) }
                    } else if let deviceCode = state?.code, let urlString = state?.url, let url = URL(string: urlString) {
                        Text("Sign in on \(site)'s page in Safari, and enter this code there.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                        Panel {
                            BesideOrBelow(spacing: 8) {
                                Text(deviceCode)
                                    .font(.mono(Size.title, .semibold))
                                    .kerning(3)
                                    .foregroundStyle(look.text)
                                    .textSelection(.enabled)
                            } second: {
                                PlainButton(words: "Copy code") { UIPasteboard.general.string = deviceCode }
                            }
                        }
                        .outlinedGroup()
                        MainButton(words: "Open \(site) sign-in page") { openURL(url) }
                        waiting("Waiting for you to sign in…")
                    } else {
                        waiting("Waiting for you to sign in…")
                    }
                case "checking":
                    waiting("Checking who's signed in…")
                default:
                    waiting("Finishing sign-in…")
                }
            }
        } else if existing != nil {
            MainButton(words: "Try again") { startProviderOAuth() }
        } else if let choice = pickedOAuth {
            let lacks = (choice.needsAName && keyName.isBlank) || keyAgents.isEmpty
            VStack(alignment: .leading, spacing: 16) {
                if choice.needsAName { Field(words: "Name", text: $keyName, prompt: "Such as Work") }
                Text("Sign in to \(choice.name) in Safari. Your gateway keeps the sign-in for all your devices.")
                    .font(.reading)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                RowGroup(title: "Agents that may use it") {
                    ForEach(choice.agents) { agent in
                        AgentRow(icon: agent.icon, name: agent.name, isOn: keyAgents.contains(agent.harness)) {
                            keyAgents.formSymmetricDifference([agent.harness])
                        }
                    }
                }
                MainButton(words: "Sign in") { startProviderOAuth() }
                    .disabled(lacks)
                if choice.allowsKey, let keyChoice = gateway.billingOptions?.keys.first(where: { $0.id == choice.id }) {
                    PlainButton(words: "Use an API key instead") {
                        pickKey(keyChoice)
                    }
                }
            }
        }
    }

    private var keyField: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("API key")
                .font(.sans(Size.note, .semibold))
                .foregroundStyle(look.quiet)
            SecureField(
                "API key",
                text: $apiKey,
                prompt: Text(keyChoice?.starts ?? "").foregroundStyle(look.quiet)
            )
            .font(.control)
            .foregroundStyle(look.text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .padding(.horizontal, 12)
            .holdsText()
            .typingGround()
            .accessibilityLabel("API key")
            .named("API key")
        }
    }

    @ViewBuilder
    private var cloudView: some View {
        VStack(alignment: .leading, spacing: 16) {
            Field(words: "Google Cloud project", text: $cloudProject, prompt: "my-project")
            Field(words: "Location", text: $cloudLocation, prompt: "global")
            Text("\(currentDevice?.name ?? "This device") signs in with the login gcloud keeps on it.")
                .font(.note)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            MainButton(words: busy ? "Checking" : "Add", busy: busy) { submitCloud() }
                .disabled(cloudProject.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
        }
    }

    private func startUp() {
        deviceId = initialDevice ?? onlineWorkers.first?.id ?? ""
        harness = existing?.harness ?? ""
        group = existing?.group
        switch existing?.signInMethod {
        case .providerOauth:
            step = .providerOAuth
            startProviderOAuth()
        case .provider:
            step = .provider
        case .some(let method) where !deviceId.isEmpty:
            pickWay(method)
        default: break
        }
    }

    private func loadAccounts(on device: String?) async {
        foundAccounts = []
        guard existing == nil, let device,
              let reply = try? await gateway.askObject(["ask": "get_accounts", "device": device]),
              let raw = reply["accounts"] as? [[String: Any]],
              !Task.isCancelled
        else { return }
        foundAccounts = raw.enumerated().compactMap { index, one in
            guard let h = one["harness"] as? String,
                  let account = one["account"] as? [String: Any],
                  let icon = one["icon"] as? String,
                  let name = one["name"] as? String,
                  let detail = one["detail"] as? String
            else { return nil }
            return FoundAccount(id: index, harness: h, account: account, icon: icon, name: name, detail: detail)
        }
    }

    private func pickFound(_ found: FoundAccount) {
        trouble = nil
        step = .checking
        Task {
            var ask: [String: Any] = [
                "ask": "add_found_profile",
                "harness": found.harness,
                "account": found.account,
            ]
            if let group { ask["group"] = group }
            do {
                let reply = try await gateway.askObject(ask)
                finishSuccess(profileId: reply["profile"] as? String)
            } catch {
                trouble = error.localizedDescription
                step = .choose
            }
        }
    }

    private func pickKey(_ key: KeyChoice) {
        trouble = nil
        picked = key
        apiKey = ""
        keyName = ""
        if let maker = key.harness {
            harness = maker
            pickWay(.key)
        } else {
            keyAgents = Set(key.agents.map(\.harness))
            step = .provider
        }
    }

    private func pickWay(_ method: SignInMethod) {
        trouble = nil
        guard let device = currentDevice else {
            trouble = "None of your devices are online."
            return
        }
        if method != .subscription, !device.agents.contains(harness) {
            step = .installing(method)
            Task {
                do {
                    try await gateway.ask(["ask": "install_agent", "device": device.id, "harness": harness])
                } catch {
                    trouble = error.localizedDescription
                    step = .choose
                }
            }
            return
        }
        beginAfterInstall(method)
    }

    private func beginAfterInstall(_ method: SignInMethod) {
        switch method {
        case .subscription: startOAuth()
        case .plan: startChatGpt()
        case .key: step = .key
        case .cloud: step = .cloud
        case .provider, .providerOauth: break
        }
    }

    private func startOAuth() {
        guard let device = currentDevice else { return }
        trouble = nil
        code = ""
        gateway.agentSignIn = nil
        step = .oauth
        Task {
            var ask: [String: Any] = [
                "ask": "start_agent_sign_in",
                "device": device.id,
                "harness": harness,
            ]
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            if let habitat { ask["habitat"] = habitat }
            do {
                try await gateway.ask(ask)
            } catch {
                trouble = error.localizedDescription
                step = .choose
            }
        }
    }

    private func hearOAuth(_ its: AgentSignInState) {
        switch its.stage {
        case "open":
            trouble = its.refused
            if its.refused != nil { code = "" }
        case "done":
            finishSuccess(profileId: its.profile)
        case "failed":
            trouble = its.why
            step = .choose
        default:
            break
        }
    }

    private func sendOAuthCode() {
        let trimmed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        busy = true
        trouble = nil
        Task {
            do {
                try await gateway.ask(["ask": "send_agent_sign_in_code", "code": trimmed])
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func startChatGpt() {
        trouble = nil
        callbackUrl = ""
        gateway.chatGptCallback = nil
        step = .chatgpt(url: nil)
        Task {
            var ask: [String: Any] = ["ask": "start_chat_gpt_sign_in"]
            if let existing { ask["profile"] = existing.id }
            do {
                let reply = try await gateway.askObject(ask)
                step = .chatgpt(url: reply["url"] as? String)
            } catch {
                trouble = error.localizedDescription
                step = .choose
            }
        }
    }

    private func finishChatGpt(back: String) {
        guard let device = currentDevice, !back.isEmpty else { return }
        busy = true
        trouble = nil
        step = .checking
        Task {
            var ask: [String: Any] = [
                "ask": "finish_chat_gpt_sign_in",
                "back": back,
                "device": device.id,
            ]
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            do {
                let reply = try await gateway.askObject(ask)
                finishSuccess(profileId: reply["profile"] as? String)
            } catch {
                trouble = error.localizedDescription
                step = .choose
            }
            busy = false
        }
    }

    private func submitKey() {
        guard let device = currentDevice else { return }
        busy = true
        trouble = nil
        Task {
            var ask: [String: Any] = [
                "ask": "add_key_profile",
                "device": device.id,
                "harness": harness,
                "key": apiKey.trimmingCharacters(in: .whitespacesAndNewlines),
            ]
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            do {
                let reply = try await gateway.askObject(ask)
                finishSuccess(profileId: reply["profile"] as? String)
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func submitProvider() {
        guard let provider = existing?.provider ?? keyChoice?.id else { return }
        busy = true
        trouble = nil
        Task {
            var ask: [String: Any] = [
                "ask": "add_provider_profile",
                "provider": provider,
                "key": apiKey.trimmingCharacters(in: .whitespacesAndNewlines),
                "agents": Array(keyAgents),
            ]
            if !keyName.isBlank { ask["name"] = keyName.trimmingCharacters(in: .whitespacesAndNewlines) }
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            do {
                let added = try await gateway.askObject(ask)["profile"] as? String
                if let added, existing == nil {
                    leaveKey(for: .models(ofProfile: added))
                } else {
                    finishSuccess(profileId: added)
                }
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func submitCloud() {
        guard let device = currentDevice else { return }
        busy = true
        trouble = nil
        Task {
            var ask: [String: Any] = [
                "ask": "add_cloud_profile",
                "device": device.id,
                "project": cloudProject.trimmingCharacters(in: .whitespacesAndNewlines),
                "location": cloudLocation.trimmingCharacters(in: .whitespacesAndNewlines),
            ]
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            do {
                let reply = try await gateway.askObject(ask)
                finishSuccess(profileId: reply["profile"] as? String)
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func finishSuccess(profileId: String?) {
        isDone = profileId != nil
        dismiss()
        if let profileId { onDone(profileId) }
    }

    private func pickOAuthProvider(_ provider: OAuthProviderChoice) {
        trouble = nil
        pickedOAuth = provider
        keyName = ""
        keyAgents = Set(provider.agents.map(\.harness))
        providerOAuthStarted = false
        step = .providerOAuth
    }

    private func startProviderOAuth() {
        guard let provider = existing?.provider ?? pickedOAuth?.id else { return }
        trouble = nil
        callbackUrl = ""
        gateway.providerSignIn = nil
        providerOAuthStarted = true
        Task {
            var ask: [String: Any] = [
                "ask": "start_provider_sign_in",
                "provider": provider,
            ]
            if let existing {
                ask["profile"] = existing.id
                if let key = existing.key { ask["key"] = key }
            } else {
                ask["agents"] = Array(keyAgents)
                if !keyName.isBlank { ask["name"] = keyName.trimmingCharacters(in: .whitespacesAndNewlines) }
            }
            if let group { ask["group"] = group }
            do {
                try await gateway.ask(ask)
            } catch {
                trouble = error.localizedDescription
                providerOAuthStarted = false
            }
        }
    }

    private func finishProviderOAuth(back: String) {
        busy = true
        trouble = nil
        Task {
            do {
                try await gateway.ask(["ask": "finish_provider_sign_in", "back": back])
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func hearProviderOAuth(_ its: ProviderSignInState) {
        switch its.stage {
        case "done":
            providerOAuthStarted = false
            if let added = its.profile, existing == nil {
                step = .models(ofProfile: added)
            } else {
                finishSuccess(profileId: its.profile)
            }
        case "failed":
            providerOAuthStarted = false
            trouble = its.why
        default:
            break
        }
    }

    private func endOAuth() {
        if case .oauth = step { gateway.tell(["ask": "end_agent_sign_in"]) }
        if case .providerOAuth = step, providerOAuthStarted {
            providerOAuthStarted = false
            gateway.tell(["ask": "end_provider_sign_in"])
        }
    }

    private func goBack() {
        endOAuth()
        trouble = nil
        let isWithinKeys = step == .provider || (step == .key && picked != nil)
        picked = nil
        pickedOAuth = nil
        leaveKey(for: isWithinKeys ? .keys : .choose)
    }

    private func leaveKey(for next: SignInStep) {
        guard !apiKey.isEmpty else {
            step = next
            return
        }
        afterKey = next
        apiKey = ""
    }
}

private enum PastedEnv {
    case one(name: String, value: String)
    case several
}

private struct EnvDialog: View {
    let variable: ProfileEnvVar?
    let save: (String, String?) -> Void
    let paste: (String) async -> PastedEnv?
    @State private var name = ""
    @State private var value: String
    @Environment(\.dismiss) private var dismiss

    init(
        variable: ProfileEnvVar?, save: @escaping (String, String?) -> Void,
        paste: @escaping (String) async -> PastedEnv? = { _ in nil }
    ) {
        (self.variable, self.save, self.paste) = (variable, save, paste)
        _value = State(initialValue: variable?.value ?? "")
    }

    var body: some View {
        ConfirmAction(
            title: variable.map { "Value for \($0.name)" } ?? "Add environment variable",
            button: variable == nil ? "Add" : "Save"
        ) {
            let named = variable?.name ?? name.trimmingCharacters(in: .whitespacesAndNewlines)
            if !named.isEmpty { save(named, value) }
        } content: {
            if variable == nil {
                Field(words: "Name", text: $name, prompt: "NAME", startsFocused: true, keepsPastedLines: true)
            }
            Field(words: "Value", text: $value, prompt: "Value", startsFocused: variable != nil)
        }
        .onChange(of: name) { before, typed in
            let hasPressedReturn = typed.count == before.count + 1 && typed.filter(\.isNewline).count > before.filter(\.isNewline).count
            if hasPressedReturn {
                name = before
                return
            }
            let isTypedByHand = before.contains("=") && abs(typed.count - before.count) <= 1
            guard typed.contains("="), !isTypedByHand else { return }
            Task {
                switch await paste(typed) {
                case .one(let itsName, let itsValue):
                    if name == typed { (name, value) = (itsName, itsValue) }
                case .several: dismiss()
                case nil: break
                }
            }
        }
    }
}
