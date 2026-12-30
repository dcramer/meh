import SwiftUI

private struct Reviewed: Codable {
    let title: String
    let about: String
    let sum: String
    let sheet: String
    let notices: [String]
    let files: [ReviewedFile]
}

private struct ReviewedFile: Codable {
    let path: String
    let since: String?
    let notes: [String]
}

struct SkillReview: View {
    let skill: SkillToReview
    let isOn: () -> Void
    @State private var read: Reviewed?
    @State private var trouble: String?
    @State private var isTurning = false
    @State private var confirmingLeave = false
    @Environment(\.dismiss) private var dismiss
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let read { shown(read) } else if trouble == nil { ProgressView().padding(.top, 8) }
                    if let trouble { FailedLine(words: trouble).named("Trouble") }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.top, 28)
                .padding(.bottom, 16)
            }
            HStack(spacing: 8) {
                if skill.hasChanged && !(skill.isOn ?? false) {
                    PlainButton(words: "Leave it off") {
                        if skill.takesAll == true {
                            confirmingLeave = true
                        } else {
                            leave()
                        }
                    }
                } else {
                    PlainButton(words: "Cancel") { dismiss() }
                }
                MainButton(words: skill.hasChanged ? "Approve" : "Turn on", busy: isTurning) { turnOn() }
                    .disabled(read == nil || isTurning)
            }
            .padding(16)
        }
        .background(look.pop.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .confirmationDialog(
            "Leave \(skill.name) off? New skills from \(skill.source) won't turn on automatically either.",
            isPresented: $confirmingLeave,
            titleVisibility: .visible
        ) {
            Button("Leave it off", role: .destructive) { leave() }
        }
        .task { await load() }
    }

    @ViewBuilder
    private func shown(_ read: Reviewed) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(read.title)
                .font(.heading)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            Text(read.about).font(.control).foregroundStyle(look.quiet)
        }
        ForEach(read.notices, id: \.self) { words in WarningLine(words: words) }
        Text(read.sheet)
            .font(.mono(13))
            .foregroundStyle(look.text)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(look.deep, in: RoundedRectangle(cornerRadius: Rounded.control))
            .named("What it says")
        if !read.files.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(read.files.enumerated()), id: \.offset) { _, file in
                    HStack(spacing: 12) {
                        Text(file.path)
                            .font(.mono(13))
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
    }

    private func load() async {
        do {
            let answer = try await gateway.ask(["ask": "review_skill", "skill": skill.asked])
            read = Gateway.read(Reviewed.self, from: answer)
        } catch {
            trouble = error.localizedDescription
        }
    }

    private func turnOn() {
        guard let read else { return }
        (isTurning, trouble) = (true, nil)
        Task {
            do {
                _ = try await gateway.ask(["ask": "turn_skill_on", "skill": skill.asked, "sum": read.sum])
                isOn()
            } catch {
                (isTurning, trouble) = (false, error.localizedDescription)
            }
        }
    }

    private func leave() {
        gateway.tell(["ask": "leave_skill_off", "skill": skill.asked])
        dismiss()
    }
}
