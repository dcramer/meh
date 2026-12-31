import SwiftUI

struct SpaceFormDevice: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let icon: String
}

struct SpaceFormProject: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let selected: Bool
    let projectIcon: ProjectIconInfo?
}

struct SpaceFormState: Codable, Equatable, Sendable {
    let id: UInt64
    let mode: String
    let title: String
    let name: String
    let namePlaceholder: String
    let device: String?
    let deviceName: String?
    let deviceIcon: String?
    let devices: [SpaceFormDevice]
    let canPickDevice: Bool
    let group: String?
    let groupLabel: String
    let groups: [String]
    let showGroup: Bool
    let groupLocked: Bool
    let linkedProjects: [SpaceFormProject]
    let brief: String
    let briefPlaceholder: String
    let showBrief: Bool
    let promoteNote: String?
    let runsDirectlyOn: String
    let whyNot: String?
    let canSubmit: Bool
    let submitting: Bool
    let error: String?
    let submitLabel: String
}

struct SpaceFormHeard: Codable, Sendable {
    let form: SpaceFormState?
}

struct SpaceFormSheet: View {
    private enum Field: Hashable { case name, brief }

    let form: SpaceFormState
    @State private var sessionId: UInt64 = 0
    @State private var name = ""
    @State private var brief = ""
    @FocusState private var focused: Field?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if let note = form.promoteNote {
                        Text(note)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                            .named("Promote note")
                    }
                    if let error = form.error {
                        FailedLine(words: error).named("Trouble")
                    }
                    nameField
                    if form.canPickDevice {
                        devicePicker
                    }
                    if form.showGroup {
                        groupSection
                    }
                    if !form.linkedProjects.isEmpty {
                        linkedProjectsSection
                    }
                    if form.showBrief {
                        briefField
                    }
                    Text(form.runsDirectlyOn)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                        .named("Runs directly on")
                    submitButton
                }
                .padding(.horizontal, Layout.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.narrow, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(look.ink.ignoresSafeArea())
            .navigationTitle(form.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { gateway.closeSpaceForm() }
                        .named("Cancel")
                }
            }
        }
        .tint(look.text)
        .onAppear { syncSession(form) }
        .onChange(of: form.id) { _, _ in syncSession(form) }
    }

    private func syncSession(_ current: SpaceFormState) {
        guard sessionId != current.id else { return }
        sessionId = current.id
        name = current.name
        brief = current.brief
        if current.mode == "create", Shot.asked == nil {
            focused = .name
        }
    }

    private var nameField: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldLabel("Name")
            TextField(
                form.namePlaceholder,
                text: $name,
                prompt: Text(form.namePlaceholder).foregroundStyle(look.quiet)
            )
            .font(.control)
            .foregroundStyle(look.text)
            .padding(12)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
            .focused($focused, equals: .name)
            .submitLabel(form.showBrief ? .next : .done)
            .disabled(form.submitting)
            .named("Name")
            .onSubmit {
                if form.showBrief {
                    focused = .brief
                } else if form.canSubmit {
                    gateway.createSpace()
                }
            }
            .onChange(of: name) { _, next in
                if sessionId == form.id, next != form.name {
                    gateway.updateSpaceForm(name: next)
                }
            }
        }
    }

    private var devicePicker: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldLabel("Device")
            Menu {
                Picker(
                    "",
                    selection: Binding(
                        get: { form.device ?? "" },
                        set: { next in
                            if !next.isEmpty, next != form.device {
                                gateway.updateSpaceForm(device: next)
                            }
                        }
                    )
                ) {
                    ForEach(form.devices) { device in
                        Label {
                            Text(device.name)
                        } icon: {
                            Drawings.shared.inMenu(device.icon)
                        }
                        .tag(device.id)
                    }
                }
                .pickerStyle(.inline)
            } label: {
                HStack(spacing: 8) {
                    if let icon = form.deviceIcon {
                        Icon(name: icon, size: Size.icon).foregroundStyle(look.quiet)
                    }
                    Text(form.deviceName ?? "Pick a device")
                        .font(.control)
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    Icon(name: "chevron-down", size: 14).foregroundStyle(look.quiet)
                }
                .padding(.horizontal, 12)
                .holdsText()
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                .contentShape(Rectangle())
            }
            .disabled(form.submitting)
            .accessibilityLabel("Device, \(form.deviceName ?? "none")")
            .named("Device")
        }
    }

    @ViewBuilder
    private var groupSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldLabel("Group")
            if form.groupLocked {
                Text(form.groupLabel)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .holdsText()
                    .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .named("Group")
            } else {
                Menu {
                    Button {
                        gateway.updateSpaceForm(group: .some(nil))
                    } label: {
                        if form.group == nil {
                            Label("No group", systemImage: "checkmark")
                        } else {
                            Text("No group")
                        }
                    }
                    ForEach(form.groups, id: \.self) { group in
                        Button {
                            gateway.updateSpaceForm(group: .some(group))
                        } label: {
                            if form.group == group {
                                Label(group, systemImage: "checkmark")
                            } else {
                                Text(group)
                            }
                        }
                    }
                } label: {
                    HStack(spacing: 8) {
                        Text(form.groupLabel)
                            .font(.control)
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        Icon(name: "chevron-down", size: 14).foregroundStyle(look.quiet)
                    }
                    .padding(.horizontal, 12)
                    .holdsText()
                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .contentShape(Rectangle())
                }
                .disabled(form.submitting)
                .accessibilityLabel("Group, \(form.groupLabel)")
                .named("Group")
            }
        }
    }

    private var linkedProjectsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            fieldLabel("Linked projects")
            Wrapping(gap: 8) {
                ForEach(form.linkedProjects) { project in
                    Button {
                        gateway.updateSpaceForm(toggleProject: project.id)
                    } label: {
                        HStack(spacing: 6) {
                            if project.selected {
                                Icon(name: "check", size: 13)
                            }
                            if let icon = project.projectIcon {
                                ProjectIconView(icon: icon, size: 16, onInverted: project.selected)
                            }
                            Text(project.name)
                                .font(.sans(Size.control, project.selected ? .medium : .regular))
                                .lineLimit(1)
                        }
                        .foregroundStyle(project.selected ? look.ink : look.text)
                        .padding(.horizontal, 12)
                        .holdsText(38)
                        .background(
                            project.selected ? look.text : look.raise2,
                            in: RoundedRectangle(cornerRadius: Rounded.control)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(Press())
                    .disabled(form.submitting)
                    .accessibilityAddTraits(project.selected ? .isSelected : [])
                    .named(project.name)
                }
            }
        }
    }

    private var briefField: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldLabel("Brief")
            TextField(
                form.briefPlaceholder,
                text: $brief,
                prompt: Text(form.briefPlaceholder).foregroundStyle(look.quiet),
                axis: .vertical
            )
            .lineLimit(4...8)
            .font(.control)
            .foregroundStyle(look.text)
            .padding(12)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
            .focused($focused, equals: .brief)
            .disabled(form.submitting)
            .named("Brief")
            .onChange(of: brief) { _, next in
                if sessionId == form.id, next != form.brief {
                    gateway.updateSpaceForm(brief: next)
                }
            }
        }
    }

    private var submitButton: some View {
        Button {
            gateway.createSpace()
        } label: {
            HStack(spacing: 8) {
                if form.submitting {
                    ProgressView().controlSize(.small).tint(look.faint)
                }
                Text(form.submitLabel)
                    .font(.sans(Size.control, .semibold))
            }
            .foregroundStyle(form.canSubmit ? look.ink : look.faint)
            .frame(maxWidth: .infinity)
            .holdsText()
            .background(
                form.canSubmit ? look.text : look.raise3,
                in: RoundedRectangle(cornerRadius: Rounded.control)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .disabled(!form.canSubmit)
        .named(form.submitLabel)
    }

    private func fieldLabel(_ title: String) -> some View {
        Text(title)
            .font(.note)
            .foregroundStyle(look.quiet)
    }
}
