import SwiftUI

struct NewThreadScreen: View {
    let showSidebar: () -> Void
    let started: (String) -> Void
    @AppStorage("lastProject") private var lastProject = ""
    @State private var project: String?
    @State private var starting = false
    @State private var trouble: String?
    @FocusState private var typing: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "New thread", showSidebar: showSidebar) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if gateway.projects.isEmpty {
                        Text("There are no projects yet. Add one on your computer, under Settings, then Projects.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Project")
                                .font(.sans(Size.note, .semibold))
                                .foregroundStyle(look.quiet)
                            Menu {
                                ForEach(gateway.projects) { one in
                                    Button(one.name) { project = one.id }
                                }
                            } label: {
                                HStack {
                                    Text(chosen?.name ?? "Pick one")
                                        .font(.control)
                                        .foregroundStyle(look.text)
                                    Spacer()
                                    Image(systemName: "chevron.up.chevron.down")
                                        .font(.system(size: 11))
                                        .foregroundStyle(look.quiet)
                                }
                                .padding(.horizontal, 12)
                                .frame(height: Size.row)
                                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                            }
                            .menuIndicator(.hidden)
                            .menuStyle(.button)
                            .buttonStyle(.plain)
                            .named("Project")
                        }
                        TextField(
                            "Message", text: typed,
                            prompt: Text("What should we work on?").foregroundStyle(look.quiet),
                            axis: .vertical
                        )
                        .font(.reading)
                        .foregroundStyle(look.text)
                        .lineLimit(5...12)
                        .focused($typing)
                        .padding(14)
                        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.frame))
                        .overlay(RoundedRectangle(cornerRadius: Rounded.frame).stroke(look.line))
                        .named("Message")
                        if let trouble {
                            HStack(alignment: .firstTextBaseline, spacing: 8) {
                                MarkView(mark: .failed)
                                Text(trouble)
                                    .font(.control)
                                    .foregroundStyle(look.text)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        MainButton(words: starting ? "Starting" : "Start", busy: starting, action: start)
                            .disabled(chosen == nil || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || starting)
                    }
                }
                .padding(16)
                .frame(maxWidth: Layout.form)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(look.ink)
        .onAppear {
            if project == nil {
                project = gateway.projects.first { $0.id == lastProject }?.id ?? gateway.projects.first?.id
            }
            if let words = Shot.asked?.typed { gateway.type(words, in: Gateway.newThread) }
        }
    }

    private var text: String { gateway.drafts[Gateway.newThread, default: ""] }

    private var typed: Binding<String> {
        Binding(get: { text }, set: { gateway.type($0, in: Gateway.newThread) })
    }

    private var chosen: ProjectInfo? {
        gateway.projects.first { $0.id == project }
    }

    private func start() {
        guard let project else { return }
        starting = true
        trouble = nil
        gateway.keepDrafts()
        let said = text
        Task {
            do {
                let data = try await gateway.ask(["ask": "start", "project": project, "text": said])
                if let thread = (try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)) as? String {
                    lastProject = project
                    if gateway.drafts[Gateway.newThread] == said { gateway.drafts[Gateway.newThread] = "" }
                    started(thread)
                }
            } catch {
                trouble = error.localizedDescription
            }
            starting = false
        }
    }
}
