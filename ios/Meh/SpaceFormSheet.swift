import SwiftUI

struct SpaceFormDevice: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let icon: String
}

struct SpaceFormProject: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let selected: Bool
    let projectIcon: ProjectIcon?
}

struct SpaceFormState: Decodable, Equatable, Sendable {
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
    let searchDevices: Bool
    let group: String?
    let groupLabel: String
    let groups: [String]
    let showGroup: Bool
    let groupLocked: Bool
    let searchGroups: Bool
    let linkedProjects: [SpaceFormProject]
    let linkedProjectsLabel: String
    let searchLinkedProjects: Bool
    let promoteNote: String?
    let runsDirectlyOn: String
    let whyNot: String?
    let canSubmit: Bool
    let submitting: Bool
    let error: String?
    let submitLabel: String
}

struct SpaceFormHeard: Decodable, Sendable {
    let form: SpaceFormState?
}

private enum SpaceFormPicker: String, Identifiable {
    case projects, devices, groups
    var id: String { rawValue }
}

struct SpaceFormSheet: View {
    private static let noGroupId = ""

    let form: SpaceFormState
    @State private var sessionId: UInt64 = 0
    @State private var name = ""
    @State private var activePicker: SpaceFormPicker?
    @FocusState private var nameFocused: Bool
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
        .onChange(of: form) { _, current in
            if activePicker == .devices, !current.canPickDevice {
                activePicker = nil
            } else if activePicker == .groups, current.groupLocked || !current.showGroup {
                activePicker = nil
            } else if activePicker == .projects, current.linkedProjects.isEmpty {
                activePicker = nil
            }
        }
        .sheet(item: $activePicker) { picker in
            pickerSheet(for: picker).coversToasts()
        }
    }

    @ViewBuilder
    private func pickerSheet(for picker: SpaceFormPicker) -> some View {
        switch picker {
        case .projects:
            PickerSheet(
                title: "Linked projects",
                searchPlaceholder: "Search projects",
                items: projectPickerItems,
                showsSearch: form.searchLinkedProjects,
                multiSelect: true,
                disabled: form.submitting,
                onSelect: { gateway.updateSpaceForm(toggleProject: $0) },
                done: { activePicker = nil }
            )
        case .devices:
            PickerSheet(
                title: "Device",
                searchPlaceholder: "Search devices",
                items: form.devices.map {
                    PickerItem(id: $0.id, name: $0.name, selected: $0.id == form.device, iconName: $0.icon)
                },
                showsSearch: form.searchDevices,
                multiSelect: false,
                disabled: form.submitting,
                onSelect: { next in
                    if !next.isEmpty, next != form.device {
                        gateway.updateSpaceForm(device: next)
                    }
                },
                done: { activePicker = nil }
            )
        case .groups:
            PickerSheet(
                title: "Group",
                searchPlaceholder: "Search groups",
                items: [PickerItem(id: Self.noGroupId, name: "No group", selected: form.group == nil)]
                    + form.groups.map { PickerItem(id: $0, name: $0, selected: form.group == $0) },
                showsSearch: form.searchGroups,
                multiSelect: false,
                disabled: form.submitting,
                onSelect: { next in
                    gateway.updateSpaceForm(group: .some(next.isEmpty ? nil : next))
                },
                done: { activePicker = nil }
            )
        }
    }

    private var projectPickerItems: [PickerItem] {
        form.linkedProjects.map {
            PickerItem(id: $0.id, name: $0.name, selected: $0.selected, projectIcon: $0.projectIcon)
        }
    }

    private func syncSession(_ current: SpaceFormState) {
        guard sessionId != current.id else { return }
        sessionId = current.id
        name = current.name
        activePicker = nil
        if current.mode == "create", Shot.asked == nil {
            nameFocused = true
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
            .typingGround()
            .focused($nameFocused)
            .submitLabel(.done)
            .disabled(form.submitting)
            .named("Name")
            .onSubmit {
                if form.canSubmit {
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
            if form.searchDevices {
                PickerField(
                    label: "Device",
                    text: form.deviceName ?? "Pick a device",
                    iconName: form.deviceIcon,
                    disabled: form.submitting
                ) {
                    activePicker = .devices
                }
            } else {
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
                    PickerFieldLabel(
                        text: form.deviceName ?? "Pick a device",
                        iconName: form.deviceIcon,
                        disabled: form.submitting
                    )
                }
                .menuStyle(.button)
                .buttonStyle(Press())
                .disabled(form.submitting)
                .accessibilityLabel("Device, \(form.deviceName ?? "none")")
                .named("Device")
            }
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
            } else if form.searchGroups {
                PickerField(
                    label: "Group",
                    text: form.groupLabel,
                    disabled: form.submitting
                ) {
                    activePicker = .groups
                }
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
                    PickerFieldLabel(text: form.groupLabel, disabled: form.submitting)
                }
                .menuStyle(.button)
                .buttonStyle(Press())
                .disabled(form.submitting)
                .accessibilityLabel("Group, \(form.groupLabel)")
                .named("Group")
            }
        }
    }

    private var linkedProjectsSection: some View {
        let selected = projectPickerItems.filter(\.selected)
        return VStack(alignment: .leading, spacing: 8) {
            fieldLabel("Linked projects")
            PickerField(
                label: "Linked projects",
                text: form.linkedProjectsLabel,
                disabled: form.submitting
            ) {
                activePicker = .projects
            }
            RemovableChips(
                items: selected,
                removePrefix: "Unlink",
                moreLabel: "linked projects",
                disabled: form.submitting,
                onRemove: { gateway.updateSpaceForm(toggleProject: $0) },
                onMore: { activePicker = .projects }
            )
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
                form.canSubmit ? look.main : look.button,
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
