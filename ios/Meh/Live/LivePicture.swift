import UIKit

final class LivePicture: UIView, UIGestureRecognizerDelegate {
    private static let mostZoom: CGFloat = 5
    private static let holdsAfter: TimeInterval = 0.3
    private static let clicksFor = Duration.milliseconds(50)
    private static let slowsBy: CGFloat = 0.996
    private static let isStill: CGFloat = 20
    private static let wheelForAPinch: CGFloat = 667

    var does: (Input) -> Void = { _ in }
    var looks = false
    let keys = Keys()
    private(set) var still: Still?

    private let drawn = CALayer()
    private var zoom: CGFloat = 1
    private var corner = CGPoint.zero
    private var landed = CGPoint.zero
    private var dragged = CGPoint.zero
    private var pinched = CGPoint.zero
    private var speed = CGPoint.zero
    private var fling: CADisplayLink?
    private var stoppedAFling = false
    private var isTurning = false

    init() {
        super.init(frame: .zero)
        clipsToBounds = true
        drawn.cornerRadius = Rounded.control
        drawn.masksToBounds = true
        layer.addSublayer(drawn)
        addSubview(keys)
        isAccessibilityElement = true
        accessibilityTraits = .image
        accessibilityIdentifier = "Screen"
        let drag = UIPanGestureRecognizer(target: self, action: #selector(drags))
        drag.maximumNumberOfTouches = 1
        drag.allowedScrollTypesMask = .all
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(holds))
        hold.minimumPressDuration = Self.holdsAfter
        let all = [
            drag, hold, UITapGestureRecognizer(target: self, action: #selector(taps)),
            UIPinchGestureRecognizer(target: self, action: #selector(pinches)),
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

    func show(_ still: Still) {
        let isTurned = self.still.map { $0.size != still.size } ?? false
        if isTurned { zoom = 1 }
        self.still = still
        withoutMotion { drawn.contents = still.contents }
        place()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        place()
    }

    override func willMove(toWindow window: UIWindow?) {
        super.willMove(toWindow: window)
        if window == nil { stop() }
    }

    private var scale: CGFloat {
        guard let size = still?.size else { return 1 }
        return min(bounds.width / size.width, bounds.height / size.height, 1) * zoom
    }

    private var shownSize: [Int] {
        guard let size = still?.size else { return [0, 0] }
        return [Int(size.width), Int(size.height)]
    }

    private func place() {
        guard let size = still?.size, !bounds.isEmpty else { return }
        let shown = CGSize(width: size.width * scale, height: size.height * scale)
        let beside = bounds.width - shown.width
        let below = bounds.height - shown.height
        corner.x = beside >= 0 ? beside / 2 : min(max(corner.x, beside), 0)
        corner.y = below >= 0 ? 0 : min(max(corner.y, below), 0)
        withoutMotion { drawn.frame = CGRect(origin: corner, size: shown) }
    }

    private func withoutMotion(_ change: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        change()
        CATransaction.commit()
    }

    private func inFrame(_ at: CGPoint) -> CGPoint {
        let last = CGPoint(x: drawn.frame.maxX - 1, y: drawn.frame.maxY - 1)
        return CGPoint(
            x: (min(max(at.x, corner.x), last.x) - corner.x) / scale,
            y: (min(max(at.y, corner.y), last.y) - corner.y) / scale)
    }

    private func mouse(_ what: String, _ at: CGPoint) {
        let at = inFrame(at)
        does(["do": "mouse", "is": what, "x": at.x, "y": at.y, "button": "left", "clicks": 1, "on": shownSize])
    }

    private func moves(by far: CGPoint) {
        let before = corner
        corner = CGPoint(x: corner.x + far.x, y: corner.y + far.y)
        place()
        let left = CGPoint(x: far.x - corner.x + before.x, y: far.y - corner.y + before.y)
        guard left != .zero else { return }
        does(["do": "wheel", "x": dragged.x, "y": dragged.y, "dx": -left.x / scale, "dy": -left.y / scale, "on": shownSize])
    }

    override func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
        if looks, gesture is UILongPressGestureRecognizer { return false }
        return gesture is UIPinchGestureRecognizer ? still != nil : drawn.frame.contains(gesture.location(in: self))
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        guard other is UIPanGestureRecognizer, let around = other.view else { return false }
        return around !== self && isDescendant(of: around)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        if let touch = touches.first { landed = touch.location(in: self) }
        stoppedAFling = fling != nil
        stop()
    }

    @objc private func taps(_ tap: UITapGestureRecognizer) {
        guard !stoppedAFling else { return }
        let at = tap.location(in: self)
        mouse("down", at)
        Task {
            try? await Task.sleep(for: Self.clicksFor)
            mouse("up", at)
        }
    }

    @objc private func holds(_ hold: UILongPressGestureRecognizer) {
        let at = hold.location(in: self)
        switch hold.state {
        case .began:
            UIImpactFeedbackGenerator(style: .light, view: self).impactOccurred()
            mouse("down", at)
        case .changed: mouse("moved", at)
        case .ended, .cancelled: mouse("up", at)
        default: break
        }
    }

    @objc private func drags(_ drag: UIPanGestureRecognizer) {
        if drag.state == .began { isTurning = looks && drag.numberOfTouches > 0 }
        if isTurning { return turns(drag) }
        switch drag.state {
        case .began:
            stop()
            dragged = inFrame(drag.location(in: self))
        case .changed:
            moves(by: drag.translation(in: self))
            drag.setTranslation(.zero, in: self)
        case .ended where !looks:
            speed = drag.velocity(in: self)
            let fling = CADisplayLink(target: self, selector: #selector(flings))
            fling.add(to: .main, forMode: .common)
            self.fling = fling
        default: break
        }
    }

    private func turns(_ drag: UIPanGestureRecognizer) {
        let at = drag.location(in: self)
        switch drag.state {
        case .began:
            mouse("down", landed)
            mouse("moved", at)
        case .changed: mouse("moved", at)
        case .ended, .cancelled: mouse("up", at)
        default: break
        }
    }

    @objc private func flings(_ link: CADisplayLink) {
        let passed = link.targetTimestamp - link.timestamp
        let slower = pow(Self.slowsBy, passed * 1000)
        speed = CGPoint(x: speed.x * slower, y: speed.y * slower)
        guard hypot(speed.x, speed.y) > Self.isStill else { return stop() }
        moves(by: CGPoint(x: speed.x * passed, y: speed.y * passed))
    }

    private func stop() {
        fling?.invalidate()
        fling = nil
    }

    @objc private func pinches(_ pinch: UIPinchGestureRecognizer) {
        let at = pinch.location(in: self)
        if pinch.state == .began { pinched = at }
        guard pinch.state == .changed, pinch.numberOfTouches > 1 else { return }
        if looks {
            let on = inFrame(at)
            does(["do": "wheel", "x": on.x, "y": on.y, "dx": 0, "dy": -log(pinch.scale) * Self.wheelForAPinch])
            return pinch.scale = 1
        }
        let before = zoom
        zoom = min(max(zoom * pinch.scale, 1), Self.mostZoom)
        pinch.scale = 1
        let by = zoom / before
        corner = CGPoint(x: at.x - (pinched.x - corner.x) * by, y: at.y - (pinched.y - corner.y) * by)
        pinched = at
        place()
    }
}
