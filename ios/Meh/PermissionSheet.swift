import SwiftUI

struct PermissionLine: Codable, Equatable, Sendable {
    let icon: String
    let words: String
    let more: String?
    let isNew: Bool
    let isProgram: Bool
    let isMono: Bool
}

struct PermissionExtension: Codable, Equatable, Sendable {
    let name: String?
    let runs: String?
    let brings: [PermissionLine]
    let may: [PermissionLine]
}

struct PermissionSource: Codable, Equatable, Sendable {
    let title: String
    let detail: String
    let url: String
}

struct PermissionSkill: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let about: String
    let contents: String
    let sum: String
    let permission: String
    let checked: Bool
}

struct PermissionFact: Codable, Equatable, Sendable {
    let label: String
    let value: String
}

struct PermissionAutomation: Codable, Equatable, Sendable {
    let kicker: String
    let facts: [PermissionFact]
    let prompt: String
}

struct PermissionConnectKey: Codable, Equatable, Sendable {
    let fixedHeader: Bool
    let headerDefault: String
    let keyLabel: String
}

struct PermissionSheetState: Codable, Equatable, Sendable {
    let id: UInt64
    let mode: String
    let title: String
    let subtitle: String
    let asker: String?
    let caution: String?
    let trouble: String?
    let over: String?
    let loading: Bool
    let busy: Bool
    let retryable: Bool?
    let extensions: [PermissionExtension]?
    let source: PermissionSource?
    let skills: [PermissionSkill]?
    let automation: PermissionAutomation?
    let connectKey: PermissionConnectKey?
    let signInProgress: String?
    let button: String
    let canApprove: Bool
    let canDecline: Bool
}

struct PermissionSheetHeard: Codable, Sendable {
    let sheet: PermissionSheetState?
}

private struct RequestedSkillRead: Codable {
    let title: String
    let about: String
    let sum: String
    let sheet: String
    let notices: [String]
    let files: [RequestedSkillFile]
}

private struct RequestedSkillFile: Codable {
    let path: String
    let since: String?
    let notes: [String]
}

struct PermissionSheet: View {
    let sheet: PermissionSheetState
    @State private var sessionId: UInt64 = 0
    @State private var header = ""
    @State private var secret = ""
    @State private var readingSkill: PermissionSkill?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var barTitle: String {
        switch sheet.mode {
        case "connect_key": "Add a key"
        case "connect_sign_in": "Sign in"
        default: "Review"
        }
    }

    private var keyReady: Bool {
        guard let cfg = sheet.connectKey else { return false }
        let hasHeader = cfg.fixedHeader || !header.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return hasHeader && !secret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        headerBlock
                        if let caution = sheet.caution, !caution.isEmpty {
                            WarningLine(words: caution)
                        }
                        if let trouble = sheet.trouble, !trouble.isEmpty {
                            FailedLine(words: trouble).named("Trouble")
                        }
                        if let over = sheet.over, !over.isEmpty {
                            Text(over)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                        } else if sheet.loading {
                            ProgressView().padding(.top, 8)
                        } else {
                            bodyContent
                        }
                    }
                    .frame(maxWidth: Layout.narrow, alignment: .leading)
                    .frame(maxWidth: .infinity)
                    .padding(.horizontal, Layout.margin)
                    .padding(.vertical, Layout.margin)
                }
                .scrollDismissesKeyboard(.interactively)
                footer
                    .frame(maxWidth: Layout.narrow)
                    .frame(maxWidth: .infinity)
            }
            .background(look.ink.ignoresSafeArea())
            .navigationTitle(barTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { gateway.closePermissionSheet() }
                        .named("Cancel")
                }
            }
            .navigationDestination(item: $readingSkill) { skill in
                RequestedSkillView(skill: skill)
            }
        }
        .tint(look.text)
        .onAppear { syncSession(sheet) }
        .onChange(of: sheet.id) { _, _ in syncSession(sheet) }
        .onChange(of: sheet.over) { _, over in
            if over != nil { readingSkill = nil }
        }
        .onChange(of: sheet.loading) { _, loading in
            if loading { readingSkill = nil }
        }
    }

    private func syncSession(_ current: PermissionSheetState) {
        guard sessionId != current.id else { return }
        sessionId = current.id
        readingSkill = nil
        secret = ""
        header = current.connectKey?.headerDefault ?? ""
    }

    @ViewBuilder
    private var headerBlock: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let kicker = sheet.automation?.kicker, !kicker.isEmpty {
                Text(kicker)
                    .font(.note)
                    .foregroundStyle(look.quiet)
            }
            Text(sheet.title)
                .font(.heading)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            if let asker = sheet.asker, !asker.isEmpty {
                Text(asker)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !sheet.subtitle.isEmpty {
                Text(sheet.subtitle)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private var bodyContent: some View {
        switch sheet.mode {
        case "connect_key":
            connectKeyFields
        case "connect_sign_in":
            if let progress = sheet.signInProgress, !progress.isEmpty {
                HStack(spacing: 10) {
                    ProgressView()
                    Text(progress)
                        .font(.control)
                        .foregroundStyle(look.text)
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
            }
        default:
            reviewSections
        }
    }

    @ViewBuilder
    private var connectKeyFields: some View {
        if let cfg = sheet.connectKey {
            if !cfg.fixedHeader {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Header")
                        .font(.note)
                        .foregroundStyle(look.quiet)
                    TextField(
                        "Header",
                        text: $header,
                        prompt: Text("Authorization").foregroundStyle(look.quiet)
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(.control)
                    .foregroundStyle(look.text)
                    .padding(12)
                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .disabled(sheet.busy)
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                Text(cfg.keyLabel)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                SecureField(
                    cfg.keyLabel,
                    text: $secret,
                    prompt: Text("Paste API key").foregroundStyle(look.quiet)
                )
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .font(.control)
                .foregroundStyle(look.text)
                .padding(12)
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                .disabled(sheet.busy)
            }
        }
    }

    @ViewBuilder
    private var reviewSections: some View {
        if let extensions = sheet.extensions {
            ForEach(Array(extensions.enumerated()), id: \.offset) { _, ext in
                extensionSection(ext)
            }
        }
        if let source = sheet.source, !source.title.isEmpty {
            RowGroup(title: "Source") {
                if !source.url.isEmpty {
                    Button {
                        gateway.tell(["ask": "open_link", "url": source.url])
                    } label: {
                        sourcePanel(source, linked: true)
                    }
                    .buttonStyle(Press())
                } else {
                    sourcePanel(source, linked: false)
                }
            }
        }
        if let skills = sheet.skills, !skills.isEmpty {
            RowGroup(title: "Skills") {
                ForEach(skills) { skill in
                    skillRow(skill)
                }
            }
        }
        if let auto = sheet.automation {
            if !auto.facts.isEmpty {
                RowGroup(title: "Details") {
                    ForEach(Array(auto.facts.enumerated()), id: \.offset) { _, fact in
                        FactRow(label: fact.label, value: fact.value)
                    }
                }
            }
            if !auto.prompt.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Prompt")
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .padding(.horizontal, 4)
                    Text(auto.prompt)
                        .font(.control)
                        .foregroundStyle(look.text)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                }
            }
        }
    }

    @ViewBuilder
    private func extensionSection(_ ext: PermissionExtension) -> some View {
        if let name = ext.name, !name.isEmpty {
            RowGroup(title: name) {
                extensionRows(ext)
            }
        } else {
            if !ext.brings.isEmpty {
                RowGroup(title: "Includes") {
                    ForEach(Array(ext.brings.enumerated()), id: \.offset) { _, line in
                        permissionLineRow(line)
                    }
                }
            }
            if !ext.may.isEmpty || !(ext.runs ?? "").isEmpty {
                RowGroup(title: "Permissions") {
                    ForEach(Array(ext.may.enumerated()), id: \.offset) { _, line in
                        permissionLineRow(line)
                    }
                    if let runs = ext.runs, !runs.isEmpty {
                        runsRow(runs)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func extensionRows(_ ext: PermissionExtension) -> some View {
        ForEach(Array(ext.brings.enumerated()), id: \.offset) { _, line in
            permissionLineRow(line)
        }
        ForEach(Array(ext.may.enumerated()), id: \.offset) { _, line in
            permissionLineRow(line)
        }
        if let runs = ext.runs, !runs.isEmpty {
            runsRow(runs)
        }
    }

    private func runsRow(_ runs: String) -> some View {
        Panel {
            HStack(alignment: .top, spacing: 10) {
                Icon(name: "terminal", size: 16)
                    .foregroundStyle(look.quiet)
                    .padding(.top, 2)
                Text(runs)
                    .font(.mono(Size.label))
                    .foregroundStyle(look.text)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func sourcePanel(_ source: PermissionSource, linked: Bool) -> some View {
        Panel {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(source.title)
                        .font(.control)
                        .foregroundStyle(look.text)
                    if !source.detail.isEmpty {
                        Text(source.detail)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                    }
                }
                Spacer(minLength: 0)
                if linked {
                    Icon(name: "external-link", size: 15)
                        .foregroundStyle(look.quiet)
                }
            }
        }
    }

    private func permissionLineRow(_ line: PermissionLine) -> some View {
        Panel {
            HStack(alignment: .top, spacing: 10) {
                Icon(name: line.icon, size: 16)
                    .foregroundStyle(look.quiet)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(line.words)
                            .font(line.isMono ? .mono(Size.label) : .control)
                            .foregroundStyle(look.text)
                        if line.isNew {
                            Text("New")
                                .font(.note)
                                .foregroundStyle(look.quiet)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1)
                                .background(look.raise2, in: Capsule())
                        }
                    }
                    if let more = line.more, !more.isEmpty {
                        Text(more)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                    }
                }
                Spacer(minLength: 0)
            }
        }
    }

    private func skillRow(_ skill: PermissionSkill) -> some View {
        Panel {
            HStack(spacing: 8) {
                Button {
                    gateway.togglePermissionSkill(skill.id)
                } label: {
                    ZStack {
                        RoundedRectangle(cornerRadius: Rounded.small)
                            .fill(skill.checked ? look.text : Color.clear)
                            .overlay(
                                RoundedRectangle(cornerRadius: Rounded.small)
                                    .stroke(skill.checked ? look.text : look.line, lineWidth: 1.5)
                            )
                            .frame(width: 22, height: 22)
                        if skill.checked {
                            Icon(name: "check", size: 14)
                                .foregroundStyle(look.ink)
                        }
                    }
                    .frame(width: Size.row, height: Size.row)
                    .contentShape(Rectangle())
                }
                .buttonStyle(Press(whenOff: 0.5))
                .disabled(sheet.busy)
                .accessibilityLabel("Include \(skill.name)")
                .accessibilityValue(skill.checked ? "On" : "Off")

                Button {
                    readingSkill = skill
                } label: {
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(skill.name)
                                    .font(.control)
                                    .foregroundStyle(look.text)
                                if !skill.contents.isEmpty {
                                    Text(skill.contents)
                                        .font(.note)
                                        .foregroundStyle(look.quiet)
                                }
                            }
                            if !skill.about.isEmpty {
                                Text(skill.about)
                                    .font(.note)
                                    .foregroundStyle(look.quiet)
                                    .lineLimit(2)
                            }
                        }
                        Spacer(minLength: 0)
                        Icon(name: "chevron-right", size: 15)
                            .foregroundStyle(look.quiet)
                    }
                    .frame(minHeight: Size.row)
                    .contentShape(Rectangle())
                }
                .buttonStyle(Press())
            }
        }
    }

    private var footer: some View {
        HStack(spacing: 8) {
            if sheet.over != nil {
                MainButton(words: "Done") { gateway.closePermissionSheet() }
            } else if sheet.mode == "connect_key" {
                MainButton(words: sheet.button, busy: sheet.busy) {
                    gateway.submitConnectorKey(header: header, secret: secret)
                }
                .disabled(!keyReady || sheet.busy)
            } else if sheet.mode == "connect_sign_in" {
                MainButton(words: sheet.button, busy: sheet.busy) {
                    gateway.startConnectSignIn()
                }
                .disabled(!sheet.canApprove)
            } else {
                if sheet.canDecline {
                    PlainButton(words: "Not now") { gateway.declinePermissionSheet() }
                        .disabled(sheet.busy)
                }
                MainButton(words: sheet.button, busy: sheet.busy) {
                    if sheet.retryable == true {
                        gateway.retryPermissionSheet()
                    } else {
                        gateway.approvePermissionSheet()
                    }
                }
                .disabled(!sheet.canApprove)
            }
        }
        .padding(16)
    }
}

private struct RequestedSkillView: View {
    let skill: PermissionSkill
    @State private var read: RequestedSkillRead?
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let read {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(read.title)
                            .font(.heading)
                            .foregroundStyle(look.text)
                            .accessibilityAddTraits(.isHeader)
                        Text(read.about)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
                    ForEach(read.notices, id: \.self) { words in WarningLine(words: words) }
                    Text(read.sheet)
                        .font(.mono(Size.label))
                        .foregroundStyle(look.text)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(look.deep, in: RoundedRectangle(cornerRadius: Rounded.control))
                    if !read.files.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            ForEach(Array(read.files.enumerated()), id: \.offset) { _, file in
                                HStack(spacing: 12) {
                                    Text(file.path)
                                        .font(.mono(Size.label))
                                        .foregroundStyle(look.text)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    ForEach([file.since].compactMap { $0 } + file.notes, id: \.self) { note in
                                        Text(note).font(.note).foregroundStyle(look.quiet)
                                    }
                                }
                                .accessibilityElement(children: .combine)
                            }
                        }
                    }
                } else if trouble == nil {
                    ProgressView().padding(.top, 8)
                }
                if let trouble { FailedLine(words: trouble) }
            }
            .frame(maxWidth: Layout.narrow, alignment: .leading)
            .frame(maxWidth: .infinity)
            .padding(16)
        }
        .background(look.ink.ignoresSafeArea())
        .navigationTitle(skill.name)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            do {
                let answer = try await gateway.ask([
                    "ask": "read_requested_skill",
                    "permission": skill.permission,
                    "id": skill.id,
                    "name": skill.name,
                    "sum": skill.sum,
                ])
                if let parsed = Gateway.read(RequestedSkillRead.self, from: answer) {
                    read = parsed
                } else {
                    trouble = "Couldn't read that skill."
                }
            } catch {
                trouble = error.localizedDescription
            }
        }
    }
}
