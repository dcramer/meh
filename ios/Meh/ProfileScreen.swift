import SwiftUI

struct ProfileScreen: View {
    let id: String
    let back: () -> Void
    @State private var renaming = false
    @State private var newName = ""
    @State private var namingGroup = false
    @State private var newGroup = ""
    @State private var removing = false
    @State private var signInDevice: String?
    @State private var signingInAgain = false
    @State private var updatingAgent = false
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
                                newName = profile.name
                                renaming = true
                            }
                            if profile.key != nil {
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
                        .buttonStyle(.plain)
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
                                    Text(needs)
                                        .font(.sans(Size.control, .medium))
                                        .foregroundStyle(look.text)
                                    Spacer(minLength: 0)
                                    if let button = profile.signInButton {
                                        PlainButton(words: button) {
                                            signInDevice = profile.signInOn
                                            signingInAgain = true
                                        }
                                    }
                                }
                            }
                            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                        }
                        if !profile.devices.isEmpty {
                            RowGroup(title: "Devices") {
                                ForEach(profile.devices) { device in
                                    Panel {
                                        HStack(spacing: 14) {
                                            Icon(name: device.icon)
                                                .foregroundStyle(look.quiet)
                                                .frame(width: 20)
                                            VStack(alignment: .leading, spacing: 1) {
                                                Text(device.name)
                                                    .font(.sans(Size.control, .semibold))
                                                    .foregroundStyle(look.text)
                                                Text(device.detail)
                                                    .font(.control)
                                                    .foregroundStyle(look.quiet)
                                            }
                                            Spacer(minLength: 0)
                                            if device.signedIn {
                                                Icon(name: "check")
                                                    .foregroundStyle(look.open)
                                            } else if device.canSignIn {
                                                PlainButton(words: "Sign in", name: "Sign in on \(device.name)") {
                                                    signInDevice = device.id
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let key = profile.key { KeySections(key: key, name: profile.name) }
                        if gateway.manages {
                            RowGroup(title: "Group") {
                                Panel {
                                    HStack(spacing: 16) {
                                        Text("Group")
                                            .font(.sans(Size.control, .medium))
                                            .foregroundStyle(look.text)
                                        Spacer(minLength: 0)
                                        Menu {
                                            Button {
                                                setGroup(nil)
                                            } label: {
                                                if profile.group == nil {
                                                    Label("None", systemImage: "checkmark")
                                                } else {
                                                    Text("None")
                                                }
                                            }
                                            ForEach(gateway.groups, id: \.self) { group in
                                                Button {
                                                    setGroup(group)
                                                } label: {
                                                    if profile.group == group {
                                                        Label(group, systemImage: "checkmark")
                                                    } else {
                                                        Text(group)
                                                    }
                                                }
                                            }
                                            Divider()
                                            Button("New group…") {
                                                newGroup = ""
                                                namingGroup = true
                                            }
                                        } label: {
                                            HStack(spacing: 6) {
                                                Text(profile.group ?? "None")
                                                    .font(.control)
                                                    .foregroundStyle(look.quiet)
                                                Icon(name: "chevron-down", size: 12)
                                                    .foregroundStyle(look.quiet)
                                            }
                                            .frame(minHeight: Size.row)
                                            .contentShape(Rectangle())
                                        }
                                        .named("Group")
                                    }
                                }
                            }
                        }
                        if let about = profile.limitsAbout {
                            RowGroup(title: "Limits") {
                                Panel {
                                    Text(about)
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                        if let update = profile.agentUpdate {
                            RowGroup(title: update.name) {
                                Panel {
                                    HStack(spacing: 12) {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(update.title)
                                                .font(.sans(Size.control, .semibold))
                                                .foregroundStyle(look.text)
                                            if !update.checked.isEmpty {
                                                Text(update.checked)
                                                    .font(.control)
                                                    .foregroundStyle(look.quiet)
                                                    .fixedSize(horizontal: false, vertical: true)
                                            }
                                        }
                                        Spacer(minLength: 0)
                                        if let act = update.act {
                                            HStack(spacing: 8) {
                                                if updatingAgent {
                                                    ProgressView().controlSize(.small)
                                                }
                                                PlainButton(
                                                    words: act == "update" ? "Update now" : "Check now"
                                                ) {
                                                    actOnAgent(act, harness: profile.harness)
                                                }
                                                .disabled(updatingAgent)
                                            }
                                        }
                                    }
                                }
                                ForEach(update.behind) { behind in
                                    Panel {
                                        HStack(spacing: 12) {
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
                                            Spacer(minLength: 0)
                                            if !behind.version.isEmpty {
                                                Text(behind.version)
                                                    .font(.code)
                                                    .foregroundStyle(look.quiet)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let trouble = gateway.trouble { FailedLine(words: trouble) }
                    }
                    .padding(.horizontal, column.margin)
                    .padding(.vertical, Layout.margin)
                    .frame(maxWidth: Layout.form, alignment: .leading)
                    .frame(maxWidth: .infinity)
                }
                .alert("Rename profile", isPresented: $renaming) {
                    TextField("Name", text: $newName)
                    Button("Cancel", role: .cancel) {}
                    Button("Rename") {
                        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty {
                            gateway.tell(["ask": "rename_profile", "profile": id, "name": trimmed])
                        }
                    }
                }
                .alert("New group", isPresented: $namingGroup) {
                    TextField("Group name", text: $newGroup)
                    Button("Cancel", role: .cancel) {}
                    Button("Save") {
                        let trimmed = newGroup.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty { setGroup(trimmed) }
                    }
                }
                .confirmationDialog(
                    "Remove \(profile.name)? \(profile.removeSummary)",
                    isPresented: $removing,
                    titleVisibility: .visible
                ) {
                    Button("Remove profile", role: .destructive) {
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
                }
            } else {
                TopBar(title: "Profile", back: back) { EmptyView() }
                Spacer()
            }
        }
        .background(look.ink)
        .onAppear { gateway.trouble = nil }
        .onDisappear { gateway.trouble = nil }
    }

    private func setGroup(_ group: String?) {
        var ask: [String: Any] = ["ask": "group_profile", "profile": id]
        if let group { ask["group"] = group }
        gateway.tell(ask)
    }

    private func actOnAgent(_ act: String, harness: String) {
        guard !updatingAgent else { return }
        updatingAgent = true
        gateway.trouble = nil
        let ask = act == "update" ? "update_agent" : "check_agent"
        Task {
            do {
                try await gateway.ask(["ask": ask, "harness": harness])
            } catch {
                gateway.trouble = error.localizedDescription
            }
            updatingAgent = false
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
    case installing(by: String)
    case oauth
    case chatgpt(url: String?)
    case keys
    case key
    case provider
    case models(ofProfile: String)
    case cloud
    case checking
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
    @State private var apiKey = ""
    @State private var keyName = ""
    @State private var keyAgents: Set<String> = []
    @State private var cloudProject = ""
    @State private var cloudLocation = "global"
    @State private var chatGptBack = ""
    @State private var busy = false
    @State private var trouble: String?
    @State private var pendingFound: FoundAccount?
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
        gateway.devices
            .filter { $0.worker && $0.online }
            .sorted {
                if $0.gateway != $1.gateway { return $0.gateway }
                return $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
            }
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
        return gateway.waysToPay?.keys.first { provider == nil ? $0.harness == harness : $0.id == provider }
    }

    private var plans: [PlanChoice] {
        let all = gateway.waysToPay?.plans ?? []
        guard let existing else { return all }
        return all.filter { $0.harness == existing.harness }
    }

    private var itsMakersKey: KeyChoice? {
        guard let existing else { return nil }
        return gateway.waysToPay?.keys.first { $0.harness == existing.harness }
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
            if let existing { "Replace the key of \(existing.name)" } else { keyChoice?.title ?? "Add an API key" }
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
                            Button("Cancel") { close() }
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
        .onChange(of: deviceId) { _, next in
            if !next.isEmpty, existing == nil {
                loadAccounts(on: next)
            }
        }
        .onChange(of: gateway.devices.map(\.agents)) {
            if case .installing(let by) = step,
               let device = currentDevice,
               device.agents.contains(harness)
            {
                beginAfterInstall(by: by)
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
        case .models:
            HStack(spacing: 12) {
                ProgressView()
                Text("Getting its models")
                    .font(.control)
                    .foregroundStyle(look.quiet)
            }
        case .cloud:
            cloudView
        case .checking:
            HStack(spacing: 12) {
                ProgressView()
                Text("Checking who's signed in…")
                    .font(.control)
                    .foregroundStyle(look.quiet)
            }
        }
    }

    private var installingView: some View {
        HStack(spacing: 12) {
            ProgressView()
            Text("Installing \(currentAgent?.name ?? "agent") on \(currentDevice?.name ?? "device"). This can take a minute.")
                .font(.control)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
        }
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
                                HStack(spacing: 6) {
                                    Text("Switch")
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                    Icon(name: "chevron-down", size: 12)
                                        .foregroundStyle(look.quiet)
                                }
                                .frame(minHeight: Size.row)
                                .contentShape(Rectangle())
                            }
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
                        pickWay(plan.by)
                    }
                }
                if let key = itsMakersKey {
                    wayRow(icon: "key", name: "API key", detail: key.name) { pickKey(key) }
                } else if existing == nil, let whose = gateway.waysToPay?.whoseKeys {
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
                                HStack(spacing: 6) {
                                    Text(group ?? "None")
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                    Icon(name: "chevron-down", size: 12)
                                        .foregroundStyle(look.quiet)
                                }
                                .frame(minHeight: Size.row)
                                .contentShape(Rectangle())
                            }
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
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Getting the page to sign in on…")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            case "open":
                if let deviceCode = state?.code, let urlString = state?.url, let url = URL(string: urlString) {
                    Text("Sign in on \(site)'s page in Safari, and enter this code there.")
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                    Panel {
                        HStack {
                            Text(deviceCode)
                                .font(.mono(22, .semibold))
                                .kerning(3)
                                .foregroundStyle(look.text)
                                .textSelection(.enabled)
                            Spacer(minLength: 0)
                            PlainButton(words: "Copy code") { UIPasteboard.general.string = deviceCode }
                        }
                    }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    MainButton(words: "Open \(site) sign-in page") { openURL(url) }
                    HStack(spacing: 10) {
                        ProgressView()
                        Text("Waiting for you to finish there…")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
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
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Checking the code…")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            default:
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Finishing sign-in…")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            }
        }
    }

    @ViewBuilder
    private func chatGptView(url: String?) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            if let url, let link = URL(string: url) {
                Text("Sign in on ChatGPT's page in Safari. If Safari doesn't hand you back automatically, paste the final page address below.")
                    .font(.reading)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                MainButton(words: "Open ChatGPT sign-in page") { openURL(link) }
                Field(words: "Callback URL", text: $chatGptBack, prompt: "http://127.0.0.1:…")
                MainButton(words: busy ? "Checking" : "Continue", busy: busy) {
                    finishChatGpt(back: chatGptBack.trimmingCharacters(in: .whitespacesAndNewlines))
                }
                .disabled(chatGptBack.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
            } else {
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Opening ChatGPT sign-in…")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            }
        }
    }

    private var keysView: some View {
        VStack(spacing: 2) {
            ForEach(gateway.waysToPay?.keys ?? []) { key in
                wayRow(icon: key.icon, name: key.name, detail: key.says) { pickKey(key) }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
    }

    private var keyView: some View {
        VStack(alignment: .leading, spacing: 16) {
            keyField
            Text("Your gateway keeps it for all your devices. It can't be read back.")
                .font(.note)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            MainButton(words: busy ? "Checking it" : existing == nil ? "Add" : "Replace key", busy: busy) { submitKey() }
                .disabled(isBlank(apiKey) || busy)
        }
    }

    private var providerView: some View {
        let choice = existing == nil ? keyChoice : nil
        let needsAName = choice?.needsAName ?? false
        let lacks = isBlank(apiKey) || (needsAName && isBlank(keyName)) || (choice != nil && keyAgents.isEmpty)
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
                        AgentRow(agent: agent, isOn: keyAgents.contains(agent.harness)) {
                            keyAgents.formSymmetricDifference([agent.harness])
                        }
                    }
                }
            }
            MainButton(words: busy ? "Checking it" : choice == nil ? "Replace key" : "Next", busy: busy) { submitProvider() }
                .disabled(lacks || busy)
        }
    }

    private func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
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
            .frame(height: Size.row)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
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
            MainButton(words: busy ? "Checking it" : "Add", busy: busy) { submitCloud() }
                .disabled(cloudProject.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
        }
    }

    private func startUp() {
        deviceId = initialDevice ?? onlineWorkers.first?.id ?? ""
        harness = existing?.harness ?? ""
        group = existing?.group
        if existing?.signInMethod == "provider" {
            step = .provider
        } else if let existing, let method = existing.signInMethod, !deviceId.isEmpty {
            pickWay(method)
        } else if existing == nil, !deviceId.isEmpty {
            loadAccounts(on: deviceId)
        }
    }

    private func loadAccounts(on device: String) {
        Task {
            guard let reply = try? await gateway.askObject(["ask": "get_accounts", "device": device]),
                  let raw = reply["accounts"] as? [[String: Any]]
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
    }

    private func pickFound(_ found: FoundAccount) {
        trouble = nil
        pendingFound = found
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
            pickWay("key")
        } else {
            keyAgents = Set(key.agents.map(\.harness))
            step = .provider
        }
    }

    private func pickWay(_ by: String) {
        trouble = nil
        guard let device = currentDevice else {
            trouble = "None of your devices are online."
            return
        }
        if by != "subscription", !device.agents.contains(harness) {
            step = .installing(by: by)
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
        beginAfterInstall(by: by)
    }

    private func beginAfterInstall(by: String) {
        switch by {
        case "subscription": startOAuth()
        case "plan": startChatGpt()
        case "key": step = .key
        case "cloud": step = .cloud
        default: break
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
        chatGptBack = ""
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
            if !isBlank(keyName) { ask["name"] = keyName.trimmingCharacters(in: .whitespacesAndNewlines) }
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

    private func endOAuth() {
        if case .oauth = step { gateway.tell(["ask": "end_agent_sign_in"]) }
    }

    private func goBack() {
        endOAuth()
        trouble = nil
        let isWithinKeys = step == .provider || (step == .key && picked != nil)
        picked = nil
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

    private func close() {
        endOAuth()
        dismiss()
    }
}
