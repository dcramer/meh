import SwiftUI

struct PlaceMenu: View {
    private static let name: CGFloat = 26
    private static let device: CGFloat = 19

    let project: ProjectInfo?
    let choices: StartChoices?
    let pickProject: (String) -> Void
    let pickDevice: (String?) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.look) private var look

    private var title: String { project?.name ?? "Choose a project" }

    var body: some View {
        Menu {
            Section("Project") {
                ForEach(gateway.projects) { one in
                    Pick(name: one.name, about: "", isOn: one.id == project?.id) { pickProject(one.id) }
                }
            }
            if let choices, choices.runsOn != nil {
                Section("Runs on") {
                    ForEach(choices.places) { place in
                        Pick(name: place.name, about: place.about, isOn: place.chosen) { pickDevice(place.device) }
                            .disabled(place.refused)
                    }
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: hasSideButtons ? 0 : 1) {
                if hasSideButtons {
                    name.onTopLine(height: choices?.runsOn == nil ? Size.row : Self.name)
                } else {
                    name
                }
                if let runsOn = choices?.runsOn {
                    Text(runsOn)
                        .font(.besideTitle)
                        .foregroundStyle(look.quiet)
                        .frame(height: hasSideButtons ? Self.device : nil)
                }
            }
            .lineLimit(1)
            .frame(minHeight: hasSideButtons ? nil : Size.bar)
            .contentShape(Rectangle())
        }
        .menuOrder(.fixed)
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
        .accessibilityLabel([title, choices?.runsOn].compactMap(\.self).joined(separator: ", "))
        .accessibilityAddTraits(.isHeader)
        .named("Project")
    }

    private var name: some View {
        HStack(spacing: 7) {
            Text(title).font(.barTitle).foregroundStyle(look.text)
            Icon(name: "chevron-down", size: 13).foregroundStyle(look.quiet)
        }
    }
}
