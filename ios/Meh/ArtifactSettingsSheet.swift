import SwiftUI

struct ArtifactSettingsTarget: Identifiable, Equatable {
    let id: String
    let name: String
    let icon: String?
}

struct ArtifactSettingsSheet: View {
    let initialName: String
    let initialIcon: String?
    let onSave: (String?, String??) -> Void

    @State private var name: String
    @State private var selectedIcon: String?
    @FocusState private var nameFocused: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.dismiss) private var dismiss
    @Environment(\.look) private var look

    private let baselineIcon: String?

    init(initialName: String, initialIcon: String?, onSave: @escaping (String?, String??) -> Void) {
        self.initialName = initialName
        self.initialIcon = initialIcon
        self.onSave = onSave
        let normalized = Self.normalizedIcon(initialIcon)
        self.baselineIcon = normalized
        _name = State(initialValue: initialName)
        _selectedIcon = State(initialValue: normalized)
    }

    private static func normalizedIcon(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
            !trimmed.isEmpty,
            trimmed != "layout-grid"
        else { return nil }
        return trimmed
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var canSave: Bool {
        !trimmedName.isEmpty && (trimmedName != initialName.trimmingCharacters(in: .whitespacesAndNewlines) || selectedIcon != baselineIcon)
    }

    private var namePatch: String? {
        trimmedName == initialName.trimmingCharacters(in: .whitespacesAndNewlines) ? nil : trimmedName
    }

    private var iconPatch: String?? {
        selectedIcon == baselineIcon ? nil : .some(selectedIcon)
    }

    private func submit() {
        guard canSave else { return }
        onSave(namePatch, iconPatch)
        dismiss()
    }

    private var columns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 4), count: 6)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Name")
                            .font(.note)
                            .foregroundStyle(look.quiet)
                        HStack(spacing: 10) {
                            Icon(name: selectedIcon ?? "layout-grid", size: 20)
                                .foregroundStyle(look.text)
                                .frame(width: 44, height: 44)
                                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                                .outlined(RoundedRectangle(cornerRadius: Rounded.control))
                            TextField("Name", text: $name, prompt: Text("Name").foregroundStyle(look.quiet))
                                .font(.control)
                                .foregroundStyle(look.text)
                                .padding(12)
                                .typingGround()
                                .focused($nameFocused)
                                .submitLabel(.done)
                                .named("Name")
                                .onSubmit { submit() }
                        }
                    }
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            Text("Icon")
                                .font(.note)
                                .foregroundStyle(look.quiet)
                            Spacer(minLength: 0)
                            if selectedIcon != nil {
                                Button("Reset") {
                                    selectedIcon = nil
                                }
                                .font(.note)
                                .foregroundStyle(look.quiet)
                                .buttonStyle(Press())
                                .named("Reset")
                            }
                        }
                        LazyVGrid(columns: columns, spacing: 4) {
                            ForEach(gateway.artifactGlyphs, id: \.self) { glyph in
                                let isSelected = selectedIcon == glyph
                                Button {
                                    selectedIcon = isSelected ? nil : glyph
                                } label: {
                                    Icon(name: glyph, size: 18)
                                        .foregroundStyle(isSelected ? look.text : look.quiet)
                                        .frame(maxWidth: .infinity, minHeight: 44)
                                        .background(
                                            isSelected ? look.pick : Color.clear,
                                            in: RoundedRectangle(cornerRadius: Rounded.control)
                                        )
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(Press())
                                .accessibilityAddTraits(isSelected ? .isSelected : [])
                                .accessibilityLabel(glyph.replacingOccurrences(of: "-", with: " "))
                            }
                        }
                        .padding(6)
                        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
                        .outlined(RoundedRectangle(cornerRadius: Rounded.card))
                    }
                }
                .padding(.horizontal, Layout.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.narrow, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(look.ink.ignoresSafeArea())
            .navigationTitle("Artifact settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .named("Cancel")
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { submit() }
                        .disabled(!canSave)
                        .named("Save")
                }
            }
        }
        .tint(look.text)
        .onAppear {
            if Shot.asked == nil { nameFocused = true }
        }
    }
}
