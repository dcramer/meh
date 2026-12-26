import UIKit

final class LivePicture: UIView, UIGestureRecognizerDelegate {
    private static let holdsAfter: TimeInterval = 0.3

    let glass = Glass()
    let keys = Keys()
    private(set) var still: Still?
    var isOpen = true
    var covered: CGFloat = 0 {
        didSet { if covered != oldValue { takesRoom() } }
    }

    private let drawn = CALayer()
    private let marks = GlassMarks()
    private let drag = UIPanGestureRecognizer()
    private let pinch = UIPinchGestureRecognizer()
    private var latest: Still?
    private var isStill = false
    private var pinched: CGPoint?
    private var isScrolling = false
    private var link: CADisplayLink?

    init() {
        super.init(frame: .zero)
        clipsToBounds = true
        layer.cornerRadius = Rounded.control
        marks.cornerRadius = Rounded.control
        drawn.masksToBounds = true
        layer.addSublayer(drawn)
        layer.addSublayer(marks)
        addSubview(keys)
        isAccessibilityElement = true
        accessibilityTraits = .image
        accessibilityIdentifier = "Screen"
        drag.addTarget(self, action: #selector(drags))
        drag.maximumNumberOfTouches = 1
        drag.allowedScrollTypesMask = .all
        pinch.addTarget(self, action: #selector(pinches))
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(holds))
        hold.minimumPressDuration = Self.holdsAfter
        let all = [
            drag, hold, pinch, UITapGestureRecognizer(target: self, action: #selector(taps)),
        ]
        for gesture in all {
            gesture.delegate = self
            addGestureRecognizer(gesture)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("it's only made in code") }

    override var accessibilityFrame: CGRect {
        get { UIAccessibility.convertToScreenCoordinates(drawn.frame.intersection(bounds), in: self) }
        set {}
    }

    func look(like tones: Tones) {
        withoutMotion { marks.look(like: tones) }
    }

    func opens(_ which: [String: Any]) {
        does("opens", which)
        takesRoom()
        if let still { shows(still.size) }
    }

    func stops() {
        does("stops")
        link?.invalidate()
        link = nil
        _ = keys.resignFirstResponder()
    }

    func show(_ still: Still) {
        latest = still
        if !isStill { present(still) }
    }

    private func present(_ still: Still) {
        let isTurned = self.still?.size != still.size
        self.still = still
        withoutMotion { drawn.contents = still.contents }
        if isTurned { shows(still.size) }
    }

    private func shows(_ size: CGSize) {
        does("shows", ["width": size.width, "height": size.height])
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        withoutMotion { marks.frame = bounds }
        takesRoom()
    }

    private func takesRoom() {
        guard !bounds.isEmpty else { return }
        does("takes_room", ["width": bounds.width, "height": bounds.height, "covered": covered])
    }

    func does(_ what: String, _ with: [String: Any] = [:]) {
        guard let now = glass.does(what, with) else { return }
        let goesLive = isStill && now.note?.isStill != true
        isStill = now.note?.isStill == true
        withoutMotion {
            if let view = now.view, let size = still?.size {
                drawn.frame = CGRect(x: view.x, y: view.y, width: size.width * view.zoom, height: size.height * view.zoom)
                drawn.cornerRadius = Rounded.control
            }
            marks.draw(now)
        }
        if now.goesOn, link == nil {
            let link = CADisplayLink(target: self, selector: #selector(goes))
            link.add(to: .main, forMode: .common)
            self.link = link
        } else if !now.goesOn {
            link?.invalidate()
            link = nil
        }
        if goesLive, let latest { present(latest) }
    }

    @objc private func goes() { does("goes") }

    private func withoutMotion(_ change: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        change()
        CATransaction.commit()
    }

    private func does(_ what: String, at: CGPoint, _ with: [String: Any] = [:]) {
        does(what, with.merging(["x": at.x, "y": at.y]) { with, _ in with })
    }

    override func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
        if !isOpen { return glass.note != nil && gesture is UITapGestureRecognizer }
        if glass.mode != .interact, gesture is UILongPressGestureRecognizer { return false }
        if gesture === drag, pinch.state == .began || pinch.state == .changed { return false }
        return still != nil
    }

    func gestureRecognizer(_ one: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        [one, other].contains(drag) && [one, other].contains(pinch)
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        guard other is UIPanGestureRecognizer, let around = other.view else { return false }
        return around !== self && isDescendant(of: around)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        if let touch = touches.first { does("lands", at: touch.location(in: self)) }
    }

    @objc private func taps(_ tap: UITapGestureRecognizer) {
        if isOpen { does("taps", at: tap.location(in: self)) } else { does("closes") }
    }

    @objc private func holds(_ hold: UILongPressGestureRecognizer) {
        if hold.state == .began { UIImpactFeedbackGenerator(style: .light, view: self).impactOccurred() }
        guard let phase = Self.phase(of: hold) else { return }
        does("holds", at: hold.location(in: self), ["is": phase])
    }

    @objc private func drags(_ drag: UIPanGestureRecognizer) {
        if drag.state == .began { isScrolling = drag.numberOfTouches == 0 }
        guard let phase = Self.phase(of: drag) else { return }
        let by = phase == "ends" ? (drag.state == .ended ? drag.velocity(in: self) : .zero) : drag.translation(in: self)
        if isScrolling {
            let zooms = !drag.modifierFlags.isDisjoint(with: [.control, .command])
            if phase == "moves" { does("scrolls", at: drag.location(in: self), ["dx": by.x, "dy": by.y, "zooms": zooms]) }
        } else {
            does("drags", at: drag.location(in: self), ["is": phase, "dx": by.x, "dy": by.y])
        }
        if phase == "moves" { drag.setTranslation(.zero, in: self) }
    }

    private static func phase(of gesture: UIGestureRecognizer) -> String? {
        switch gesture.state {
        case .began: "begins"
        case .changed: "moves"
        case .ended, .cancelled: "ends"
        default: nil
        }
    }

    @objc private func pinches(_ pinch: UIPinchGestureRecognizer) {
        let at = pinch.location(in: self)
        if pinch.state == .began {
            drag.isEnabled = false
            drag.isEnabled = true
        }
        guard pinch.state == .changed, pinch.numberOfTouches > 1 else {
            pinched = nil
            return
        }
        let before = pinched ?? at
        does("pinches", at: at, ["by": pinch.scale, "dx": at.x - before.x, "dy": at.y - before.y])
        pinch.scale = 1
        pinched = at
    }
}
