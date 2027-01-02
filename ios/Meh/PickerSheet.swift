import SwiftUI

struct PickerItem: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    var selected = false
    var iconName: String? = nil
    var projectIcon: ProjectIcon? = nil
}

struct PickerFieldLabel: View {
    let text: String
    var iconName: String? = nil
    var disabled = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            if let iconName {
                Icon(name: iconName, size: Size.icon).foregroundStyle(look.quiet)
            }
            Text(text)
                .font(.control)
                .foregroundStyle(disabled ? look.faint : look.text)
                .lineLimit(1)
            Spacer(minLength: 0)
            Icon(name: "chevron-down", size: 14).foregroundStyle(look.quiet)
        }
        .padding(.horizontal, 12)
        .holdsText()
        .background(look.button, in: RoundedRectangle(cornerRadius: Rounded.control))
        .contentShape(Rectangle())
    }
}

struct PickerField: View {
    let label: String
    let text: String
    var iconName: String? = nil
    var disabled = false
    let action: () -> Void

    var body: some View {
        Button {
            Keyboard.dismiss()
            action()
        } label: {
            PickerFieldLabel(text: text, iconName: iconName, disabled: disabled)
        }
        .buttonStyle(Press())
        .disabled(disabled)
        .accessibilityLabel("\(label), \(text)")
        .named(label)
    }
}

struct RemovableChips: View {
    private static let maxInline = 8

    let items: [PickerItem]
    let removePrefix: String
    let moreLabel: String
    var disabled = false
    let onRemove: (String) -> Void
    let onMore: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        let visible = Array(items.prefix(Self.maxInline))
        let hiddenCount = max(0, items.count - visible.count)
        if !visible.isEmpty {
            Wrapping(gap: 8) {
                ForEach(visible) { item in
                    Button {
                        onRemove(item.id)
                    } label: {
                        HStack(spacing: 6) {
                            if let icon = item.projectIcon {
                                ProjectIconView(icon: icon, size: 16)
                            } else if let iconName = item.iconName {
                                Icon(name: iconName, size: 14).foregroundStyle(look.quiet)
                            }
                            Text(item.name)
                                .font(.control)
                                .lineLimit(1)
                            Icon(name: "x", size: 12).foregroundStyle(look.quiet)
                        }
                        .foregroundStyle(disabled ? look.faint : look.text)
                        .padding(.leading, 10)
                        .padding(.trailing, 8)
                        .holdsText(36)
                        .background(look.button, in: RoundedRectangle(cornerRadius: Rounded.control))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(Press())
                    .disabled(disabled)
                    .accessibilityLabel("\(removePrefix) \(item.name)")
                    .named("\(removePrefix) \(item.name)")
                }
                if hiddenCount > 0 {
                    Button {
                        Keyboard.dismiss()
                        onMore()
                    } label: {
                        Text("+\(hiddenCount) more")
                            .font(.control)
                            .foregroundStyle(disabled ? look.faint : look.quiet)
                            .padding(.horizontal, 10)
                            .holdsText(36)
                            .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(Press())
                    .disabled(disabled)
                    .accessibilityLabel("Show \(hiddenCount) more \(moreLabel)")
                    .named("More \(moreLabel)")
                }
            }
        }
    }
}

struct PickerSheet: View {
    let title: String
    let searchPlaceholder: String
    let items: [PickerItem]
    let showsSearch: Bool
    var multiSelect = true
    var disabled = false
    let onSelect: (String) -> Void
    let done: () -> Void
    @State private var typed = ""
    @State private var initialSelected: Set<String> = []
    @Environment(\.look) private var look

    private var ordered: [PickerItem] {
        guard multiSelect else { return items }
        let selected = items.filter { initialSelected.contains($0.id) }
        let rest = items.filter { !initialSelected.contains($0.id) }
        return selected + rest
    }

    private var words: [Substring] { typed.split(separator: " ") }

    private var shown: [PickerItem] {
        guard !words.isEmpty else { return ordered }
        return ordered.filter { item in
            words.allSatisfy { item.name.localizedCaseInsensitiveContains($0) }
        }
    }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 12) {
                if showsSearch {
                    FilterField(words: searchPlaceholder, typed: $typed, hasIcon: true)
                        .named(searchPlaceholder)
                }
                if shown.isEmpty {
                    Text(words.isEmpty ? "Nothing to choose." : "No matches.")
                        .font(.control)
                        .foregroundStyle(look.quiet)
                    Spacer(minLength: 0)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 1) {
                            ForEach(shown) { item in
                                itemRow(item)
                            }
                        }
                        .outlinedGroup()
                        .padding(.bottom, Layout.margin)
                    }
                    .scrollDismissesKeyboard(.immediately)
                }
            }
            .padding(.horizontal, Layout.margin)
            .padding(.top, Layout.margin)
            .frame(maxWidth: Layout.form, maxHeight: .infinity, alignment: .topLeading)
            .frame(maxWidth: .infinity)
            .background(look.ink.ignoresSafeArea())
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: multiSelect ? .confirmationAction : .cancellationAction) {
                    Button(multiSelect ? "Done" : "Cancel", action: done)
                        .named(multiSelect ? "Done" : "Cancel")
                }
            }
        }
        .tint(look.text)
        .onAppear {
            initialSelected = Set(items.filter(\.selected).map(\.id))
        }
    }

    private func itemRow(_ item: PickerItem) -> some View {
        Button {
            onSelect(item.id)
            if !multiSelect {
                done()
            }
        } label: {
            Panel(isSlim: true) {
                HStack(spacing: 12) {
                    if multiSelect {
                        Tick(ticked: item.selected ? .all : .none)
                    }
                    if let icon = item.projectIcon {
                        ProjectIconView(icon: icon, size: 18)
                    } else if let iconName = item.iconName {
                        Icon(name: iconName, size: Size.icon).foregroundStyle(look.quiet)
                    }
                    Text(item.name)
                        .font(.control)
                        .foregroundStyle(disabled ? look.faint : look.text)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if !multiSelect, item.selected {
                        Icon(name: "check", size: 14).foregroundStyle(look.text)
                    }
                }
            }
        }
        .buttonStyle(Press())
        .disabled(disabled)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(item.selected ? .isSelected : [])
        .named(item.name)
    }
}
