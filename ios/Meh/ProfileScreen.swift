import SwiftUI

struct ProfileScreen: View {
    let id: String
    let showSidebar: () -> Void
    let back: () -> Void
    @State private var renaming = false
    @State private var newName = ""
    @State private var namingGroup = false
    @State private var newGroup = ""
    @State private var removing = false
    @State private var signInDevice: String?
    @State private var signingInAgain = false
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
                    back: back,
                    showSidebar: showSidebar
                ) {
                    Menu {
                        Button("Rename") {
                            newName = profile.name
                            renaming = true
                        }
                        if profile.canSignInAgain {
                            Button("Sign in again") { signingInAgain = true }
                        }
                        Divider()
                        Button("Remove…", role: .destructive) { removing = true }
                    } label: {
                        Icon(name: "ellipsis")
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
                ScrollView {
                    VStack(alignment: .leading, spacing: 28) {
                        if profile.needsSignIn {
                            Panel {
                                HStack(spacing: 12) {
                                    StateMark(state: .needsYou)
                                    Text("Not signed in")
                                        .font(.sans(Size.control, .medium))
                                        .foregroundStyle(look.text)
                                    Spacer(minLength: 0)
                                    if let first = firstSignInDevice(for: profile) {
                                        PlainButton(words: "Sign in") { signInDevice = first }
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
                    let chosen = signInDevice ?? firstSignInDevice(for: profile)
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
                TopBar(title: "Profile", back: back, showSidebar: showSidebar) { EmptyView() }
                Spacer()
            }
        }
        .background(look.ink)
        .onAppear { gateway.trouble = nil }
        .onDisappear { gateway.trouble = nil }
    }

    private func firstSignInDevice(for profile: ProfileInfo) -> String? {
        profile.devices.first(where: { $0.canSignIn })?.id
            ?? gateway.devices.first(where: { $0.worker && $0.online && $0.gateway })?.id
            ?? gateway.devices.first(where: { $0.worker && $0.online })?.id
    }

    private func setGroup(_ group: String?) {
        var ask: [String: Any] = ["ask": "group_profile", "profile": id]
        if let group { ask["group"] = group }
        gateway.tell(ask)
    }
}

private struct FoundAccount: Identifiable {
    let id: Int
    let harness: String
    let account: [String: Any]
    let name: String
    let detail: String
}

private enum SignInStep: Equatable {
    case choose
    case installing(by: String)
    case oauth(terminal: String, state: AgentSignInState)
    case chatgpt(url: String?)
    case key
    case cloud
    case checking
}

struct AddProfileSheet: View {
    let existing: ProfileInfo?
    let initialDevice: String?
    let onDone: (String) -> Void

    @State private var deviceId: String = ""
    @State private var harness: String = ""
    @State private var group: String?
    @State private var step: SignInStep = .choose
    @State private var foundAccounts: [FoundAccount] = []
    @State private var code = ""
    @State private var apiKey = ""
    @State private var cloudProject = ""
    @State private var cloudLocation = "global"
    @State private var chatGptBack = ""
    @State private var busy = false
    @State private var trouble: String?
    @State private var activeTerminal: String?
    @State private var pendingFound: FoundAccount?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    init(existing: ProfileInfo? = nil, initialDevice: String? = nil, onDone: @escaping (String) -> Void) {
        self.existing = existing
        self.initialDevice = initialDevice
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
        gateway.agentChoices.first { $0.harness == harness } ?? gateway.agentChoices.first
    }

    private var title: String {
        switch step {
        case .choose:
            existing == nil ? "Add profile" : "Sign in to \(existing?.name ?? "profile")"
        case .installing:
            "Installing \(currentAgent?.name ?? "agent")"
        case .oauth:
            "Sign in on \(currentDevice?.name ?? "device")"
        case .chatgpt:
            "Sign in to ChatGPT"
        case .key:
            currentAgent?.keyTitle ?? "Add an API key"
        case .cloud:
            "Use a Google Cloud project"
        case .checking:
            "Checking sign-in"
        }
    }

    var body: some View {
        NavigationStack {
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
            .background(look.ink.ignoresSafeArea())
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    if step == .choose || existing != nil {
                        Button("Cancel") { close() }
                    } else {
                        Button("Back") { goBack() }
                    }
                }
            }
        }
        .tint(look.text)
        .onAppear { startUp() }
        .onDisappear { cancelTerminal() }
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
            HStack(spacing: 12) {
                ProgressView()
                Text("Installing \(currentAgent?.name ?? "agent") on \(currentDevice?.name ?? "device"). This can take a minute.")
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        case .oauth(let terminal, let state):
            oauthView(terminal: terminal, state: state)
        case .chatgpt(let url):
            chatGptView(url: url)
        case .key:
            keyView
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
            if !gateway.agentChoices.isEmpty {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Agent")
                        .font(.heading)
                        .foregroundStyle(look.text)
                    Segments(
                        choices: gateway.agentChoices.map { ($0.harness, $0.shortName) },
                        chosen: $harness
                    )
                }
            }
            if let agent = currentAgent {
                let already = foundAccounts.filter { $0.harness == agent.harness }
                RowGroup(title: "Way to sign in") {
                    ForEach(already) { found in
                        Button {
                            pickFound(found)
                        } label: {
                            Panel {
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(found.name)
                                            .font(.sans(Size.control, .semibold))
                                            .foregroundStyle(look.text)
                                        Text(found.detail)
                                            .font(.control)
                                            .foregroundStyle(look.quiet)
                                    }
                                    Spacer(minLength: 0)
                                    Icon(name: "chevron-left", size: 14)
                                        .foregroundStyle(look.quiet)
                                        .rotationEffect(.degrees(180))
                                }
                            }
                        }
                        .buttonStyle(Press())
                    }
                    ForEach(agent.ways) { way in
                        Button {
                            pickWay(way.by)
                        } label: {
                            Panel {
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(way.name)
                                            .font(.sans(Size.control, .semibold))
                                            .foregroundStyle(look.text)
                                        if !way.detail.isEmpty {
                                            Text(way.detail)
                                                .font(.control)
                                                .foregroundStyle(look.quiet)
                                                .fixedSize(horizontal: false, vertical: true)
                                        }
                                    }
                                    Spacer(minLength: 0)
                                    Icon(name: "chevron-left", size: 14)
                                        .foregroundStyle(look.quiet)
                                        .rotationEffect(.degrees(180))
                                }
                            }
                        }
                        .buttonStyle(Press())
                        .named(way.name)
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

    @ViewBuilder
    private func oauthView(terminal: String, state: AgentSignInState) -> some View {
        let site = currentAgent?.siteName ?? "the provider"
        VStack(alignment: .leading, spacing: 18) {
            switch state.stage {
            case "starting":
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Getting the page to sign in on…")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                }
            case "open":
                if let deviceCode = state.code, let urlString = state.url, let url = URL(string: urlString) {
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
                } else if let urlString = state.url, let url = URL(string: urlString) {
                    Text("Sign in on \(site)'s page in Safari, then paste the code or callback URL back here.")
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                    MainButton(words: "Open \(site) sign-in page") { openURL(url) }
                    Field(words: "Code or callback URL", text: $code, prompt: "Paste code or URL")
                    MainButton(words: busy ? "Sending" : "Continue", busy: busy) {
                        sendOAuthCode(terminal: terminal)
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
        .task(id: terminal) {
            await pollOAuth(terminal: terminal)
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

    @ViewBuilder
    private var keyView: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                Text("API key")
                    .font(.sans(Size.note, .semibold))
                    .foregroundStyle(look.quiet)
                SecureField(
                    "API key",
                    text: $apiKey,
                    prompt: Text(currentAgent?.keyPlaceholder ?? "sk-…").foregroundStyle(look.quiet)
                )
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .frame(height: Size.row)
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                .named("API key")
            }
            Text("Your gateway keeps it for all your devices. It can't be read back.")
                .font(.note)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
            MainButton(words: busy ? "Checking it" : "Add", busy: busy) { submitKey() }
                .disabled(apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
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
        harness = existing?.harness ?? gateway.agentChoices.first?.harness ?? "claude"
        group = existing?.group
        if let existing, let method = existing.signInMethod, !deviceId.isEmpty {
            pickWay(method)
        } else if !deviceId.isEmpty {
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
                      let name = one["name"] as? String,
                      let detail = one["detail"] as? String
                else { return nil }
                return FoundAccount(id: index, harness: h, account: account, name: name, detail: detail)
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

    private func pickWay(_ by: String) {
        trouble = nil
        guard let device = currentDevice else {
            trouble = "None of your devices are online."
            return
        }
        if !device.agents.contains(harness) {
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
        step = .checking
        Task {
            var ask: [String: Any] = [
                "ask": "start_agent_sign_in",
                "device": device.id,
                "harness": harness,
            ]
            if let existing { ask["profile"] = existing.id }
            do {
                let reply = try await gateway.askObject(ask)
                guard let terminal = reply["terminal"] as? String else {
                    throw Trouble(text: "Couldn't start sign-in")
                }
                activeTerminal = terminal
                step = .oauth(
                    terminal: terminal,
                    state: AgentSignInState(stage: "starting", url: nil, code: nil, complaint: nil)
                )
            } catch {
                trouble = error.localizedDescription
                step = .choose
            }
        }
    }

    private func pollOAuth(terminal: String) async {
        guard let device = currentDevice else { return }
        while !Task.isCancelled && activeTerminal == terminal {
            do {
                let data = try await gateway.ask([
                    "ask": "poll_agent_sign_in",
                    "device": device.id,
                    "terminal": terminal,
                ])
                guard let next = Gateway.read(AgentSignInState.self, from: data) else { break }
                if next.stage == "done" {
                    activeTerminal = nil
                    finishOAuth(complaint: next.complaint)
                    return
                }
                step = .oauth(terminal: terminal, state: next)
            } catch {
                if activeTerminal == terminal {
                    activeTerminal = nil
                    trouble = error.localizedDescription
                    step = .choose
                }
                return
            }
            try? await Task.sleep(for: .milliseconds(400))
        }
    }

    private func sendOAuthCode(terminal: String) {
        guard let device = currentDevice else { return }
        let trimmed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        busy = true
        trouble = nil
        Task {
            do {
                try await gateway.ask([
                    "ask": "send_agent_sign_in_code",
                    "device": device.id,
                    "terminal": terminal,
                    "code": trimmed,
                ])
                step = .oauth(
                    terminal: terminal,
                    state: AgentSignInState(stage: "checking", url: nil, code: nil, complaint: nil)
                )
            } catch {
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    private func finishOAuth(complaint: String?) {
        guard let device = currentDevice else { return }
        step = .checking
        Task {
            var ask: [String: Any] = [
                "ask": "finish_agent_sign_in",
                "device": device.id,
                "harness": harness,
            ]
            if let existing { ask["profile"] = existing.id }
            if let group { ask["group"] = group }
            do {
                let reply = try await gateway.askObject(ask)
                finishSuccess(profileId: reply["profile"] as? String)
            } catch {
                trouble = complaint ?? error.localizedDescription
                step = .choose
            }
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
        activeTerminal = nil
        dismiss()
        if let profileId { onDone(profileId) }
    }

    private func cancelTerminal() {
        guard let terminal = activeTerminal, let device = currentDevice else { return }
        activeTerminal = nil
        gateway.tell(["ask": "cancel_agent_sign_in", "device": device.id, "terminal": terminal])
    }

    private func goBack() {
        cancelTerminal()
        trouble = nil
        step = .choose
    }

    private func close() {
        cancelTerminal()
        dismiss()
    }
}
