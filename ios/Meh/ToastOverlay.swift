import SwiftUI
import UIKit

struct Saving: Decodable, Identifiable, Equatable, Sendable {
    let id: UInt64
    let name: String
    let words: String
    let part: Double
}

struct SavingsHeard: Decodable, Sendable {
    let savings: [Saving]
}

struct Toast: Decodable, Identifiable, Equatable, Sendable {
    enum Kind: String, Decodable, Equatable, Sendable {
        case failed
        case cant
        case done
    }

    let id: UInt64
    let kind: Kind
    let icon: String
    let what: String
    let more: String?
    let action: String?

    var spoken: String {
        if let more, !more.isEmpty { return "\(what). \(more)" }
        return what
    }
}

struct ToastsHeard: Decodable, Sendable {
    let toasts: [Toast]
}

struct ToastOverlay: View {
    private static let maxWidth: CGFloat = 360

    let alignment: Alignment
    let topInset: CGFloat
    var leadingInset: CGFloat = Layout.margin
    var trailingInset: CGFloat = Layout.margin
    var maxHeight: CGFloat? = nil
    @State private var expandedDownloads = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.textScale) private var scale

    private var horizontal: HorizontalAlignment {
        switch alignment.horizontal {
        case .trailing: .trailing
        case .leading: .leading
        default: .center
        }
    }

    private var isTight: Bool {
        if let maxHeight, maxHeight < 220 { return true }
        return scale.isLarge || gateway.toasts.count >= 2
    }

    private var collapsesDownloads: Bool {
        gateway.savings.count > 1 && isTight && !expandedDownloads
    }

    private var visibleToasts: [Toast] {
        guard let maxHeight, maxHeight < 160, let latest = gateway.toasts.last else {
            return gateway.toasts
        }
        return [latest]
    }

    private var transition: AnyTransition {
        reduceMotion || Motion.still ? .identity : .opacity.combined(with: .offset(y: -8))
    }

    var body: some View {
        if !gateway.savings.isEmpty || !gateway.toasts.isEmpty {
            VStack(alignment: horizontal, spacing: 6) {
                if collapsesDownloads {
                    SavingSummaryCard(savings: gateway.savings) { expandedDownloads = true }
                        .frame(maxWidth: Self.maxWidth)
                        .transition(transition)
                } else {
                    ForEach(gateway.savings) { saving in
                        SavingCard(saving: saving) {
                            gateway.tell(["ask": "stop_saving", "saving": saving.id])
                        }
                        .frame(maxWidth: Self.maxWidth)
                        .transition(transition)
                    }
                }
                ForEach(visibleToasts) { toast in
                    ToastCard(
                        toast: toast,
                        dismiss: { gateway.closeToast(toast.id) },
                        runAction: { gateway.runToastAction(toast.id) }
                    )
                    .frame(maxWidth: Self.maxWidth)
                    .transition(transition)
                }
            }
            .padding(.top, topInset)
            .padding(.leading, leadingInset)
            .padding(.trailing, trailingInset)
            .frame(maxWidth: .infinity, maxHeight: maxHeight.map { $0 + topInset }, alignment: alignment)
            .clipped()
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment)
            .animation(reduceMotion ? nil : Motion.usual, value: gateway.toasts)
            .animation(reduceMotion ? nil : Motion.quick, value: gateway.savings)
            .animation(reduceMotion ? nil : Motion.quick, value: expandedDownloads)
            .onChange(of: gateway.savings.count) { _, count in
                if count <= 1 { expandedDownloads = false }
            }
            .onChange(of: gateway.toasts, initial: true) { _, toasts in
                announce(toasts)
            }
            .onChange(of: gateway.lock.isUp) { _, _ in
                announce(gateway.toasts)
            }
            .onChange(of: gateway.isToastsVisible) { _, _ in
                announce(gateway.toasts)
            }
        }
    }

    private func announce(_ toasts: [Toast]) {
        guard !gateway.lock.isUp, gateway.isToastsVisible else { return }
        for toast in toasts where gateway.announcedToasts.insert(toast.id).inserted {
            var message = AttributedString(toast.spoken)
            if toast.kind == .failed {
                message.accessibilitySpeechAnnouncementPriority = .high
            }
            AccessibilityNotification.Announcement(message).post()
        }
    }
}

private struct CoversToasts: ViewModifier {
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        content
            .onAppear { gateway.coveringSheets += 1 }
            .onDisappear { gateway.coveringSheets = max(0, gateway.coveringSheets - 1) }
    }
}

extension View {
    func coversToasts() -> some View {
        modifier(CoversToasts())
    }
}

private struct SavingCard: View {
    let saving: Saving
    let stop: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Icon(name: "download", size: Size.icon)
                .foregroundStyle(look.toastQuiet)
            BesideOrBelow(spacing: 8) {
                Text(saving.name)
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.ink)
                    .lineLimit(1)
                    .truncationMode(.middle)
            } second: {
                Text(saving.words)
                    .font(.note)
                    .monospacedDigit()
                    .foregroundStyle(look.toastQuiet)
                    .fixedSize()
            }
            Spacer(minLength: 0)
            Button(action: stop) {
                Icon(name: "x", size: 14)
                    .foregroundStyle(look.toastQuiet)
                    .frame(width: Size.row, height: Size.row)
                    .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .accessibilityLabel("Stop saving \(saving.name)")
            .named("Stop saving \(saving.name)")
        }
        .padding(.leading, 12)
        .padding(.trailing, 2)
        .frame(minHeight: Size.row)
        .overlay(alignment: .bottomLeading) {
            GeometryReader { space in
                Rectangle()
                    .fill(look.toastRaise)
                    .overlay(alignment: .leading) {
                        Rectangle()
                            .fill(look.toastQuiet)
                            .frame(width: space.size.width * min(max(saving.part, 0), 1))
                    }
            }
            .frame(height: 3)
        }
        .background(look.text)
        .clipShape(RoundedRectangle(cornerRadius: Rounded.card))
        .named("Saving")
    }
}

private struct SavingSummaryCard: View {
    let savings: [Saving]
    let expand: () -> Void
    @Environment(\.look) private var look

    private var part: Double {
        guard !savings.isEmpty else { return 0 }
        let total = savings.reduce(0.0) { $0 + min(max($1.part, 0), 1) }
        return total / Double(savings.count)
    }

    var body: some View {
        Button(action: expand) {
            HStack(spacing: 8) {
                Icon(name: "download", size: Size.icon)
                    .foregroundStyle(look.toastQuiet)
                Text("Saving \(savings.count) files")
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.ink)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Icon(name: "chevron-down", size: 14)
                    .foregroundStyle(look.toastQuiet)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: Size.row)
            .overlay(alignment: .bottomLeading) {
                GeometryReader { space in
                    Rectangle()
                        .fill(look.toastRaise)
                        .overlay(alignment: .leading) {
                            Rectangle()
                                .fill(look.toastQuiet)
                                .frame(width: space.size.width * part)
                        }
                }
                .frame(height: 3)
            }
            .background(look.text)
            .clipShape(RoundedRectangle(cornerRadius: Rounded.card))
        }
        .buttonStyle(Press())
        .accessibilityLabel("Saving \(savings.count) files, show each")
        .named("Saving summary")
    }
}

private struct ToastCard: View {
    let toast: Toast
    let dismiss: () -> Void
    let runAction: () -> Void
    @State private var lift: CGFloat = 0
    @Environment(\.look) private var look

    private var markColor: Color {
        switch toast.kind {
        case .failed: look.toastFailed
        case .cant: look.toastQuiet
        case .done: look.ink
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(name: toast.icon, size: 12)
                .foregroundStyle(look.text)
                .frame(width: 18, height: 18)
                .background(markColor, in: Circle())
                .padding(.top, 1)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(toast.what)
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.ink)
                    .fixedSize(horizontal: false, vertical: true)
                if let more = toast.more, !more.isEmpty {
                    Text(more)
                        .font(.control)
                        .foregroundStyle(look.toastQuiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let actionLabel = toast.action, !actionLabel.isEmpty {
                Button(action: runAction) {
                    Text(actionLabel)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.ink)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(look.toastRaise, in: RoundedRectangle(cornerRadius: Rounded.control))
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .accessibilityLabel(actionLabel)
                .named(actionLabel)
            }
            if toast.kind == .failed {
                Button(action: dismiss) {
                    Icon(name: "x", size: 14)
                        .foregroundStyle(look.toastQuiet)
                        .frame(width: Size.row, height: Size.row)
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .padding(.top, -11)
                .padding(.trailing, -10)
                .padding(.bottom, -11)
                .accessibilityLabel("Close")
                .named("Close")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 12)
        .padding(.vertical, 11)
        .background(look.text, in: RoundedRectangle(cornerRadius: Rounded.card))
        .contentShape(RoundedRectangle(cornerRadius: Rounded.card))
        .offset(y: lift)
        .gesture(
            DragGesture(minimumDistance: 10)
                .onChanged { value in
                    if value.translation.height < 0 { lift = value.translation.height }
                }
                .onEnded { value in
                    if value.translation.height < -24 || value.predictedEndTranslation.height < -48 {
                        dismiss()
                    } else {
                        withAnimation(Motion.quick) { lift = 0 }
                    }
                }
        )
        .accessibilityElement(children: (toast.kind == .failed || toast.action != nil) ? .contain : .combine)
        .accessibilityLabel(toast.spoken)
        .accessibilityAction(named: "Close", dismiss)
        .named(toast.kind == .failed ? "Trouble" : "Toast")
    }
}
