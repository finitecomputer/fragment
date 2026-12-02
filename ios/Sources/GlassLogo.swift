import CoreMotion
import SwiftUI

/// How the logo is turned, read once a frame. Fused device motion rather than
/// the raw accelerometer: gravity without the hand's shake, and no permission.
/// Polled by the frame, so sensor samples never reach SwiftUI's update cycle.
@MainActor
final class GlassTilt {
    private let motion = CMMotionManager()
    private var rest: SIMD2<Double>?
    private var tilt = SIMD2<Double>.zero
    private var center: Double?
    private var last: Date?
    private var drift = 0.0

    func start() {
        guard motion.isDeviceMotionAvailable, !motion.isDeviceMotionActive else { return }
        motion.deviceMotionUpdateInterval = 1 / 60
        motion.startDeviceMotionUpdates()
    }

    func stop() {
        motion.stopDeviceMotionUpdates()
        rest = nil
    }

    /// The side of the logo nearest the viewer, in screen axes (y runs down).
    /// The logo keeps still in the world as the phone turns around it, so the
    /// edge that tips away brings that side of the logo forward.
    nonisolated static func lean(gravityX: Double, gravityY: Double) -> SIMD2<Double> {
        SIMD2(gravityX, -gravityY)
    }

    /// Advances to `date`: the turn in radians and the logo's center, both
    /// eased the same at any frame rate. No place yet, so no center.
    func frame(_ date: Date, place: Double?) -> (tilt: SIMD2<Double>, center: Double?) {
        let step = min(last.map { date.timeIntervalSince($0) } ?? 0, 0.1)
        last = date
        drift += step
        // The float the web's logo has, so it lives on a phone at rest too.
        var target = SIMD2(cos(drift / 2.6), sin(drift / 2.6)) * 0.07
        if let gravity = motion.deviceMotion?.gravity {
            let now = Self.lean(gravityX: gravity.x, gravityY: gravity.y)
            // However the phone is held becomes straight on, after a moment.
            let settled = rest ?? now
            let next = settled + (now - settled) * (1 - exp(-step / 2.5))
            rest = next
            target += ((now - next) * 1.5).clamped(lowerBound: .init(repeating: -0.6), upperBound: .init(repeating: 0.6))
        }
        tilt += (target - tilt) * (1 - exp(-step / 0.07))
        guard let place else { return (tilt, nil) }
        let from = center ?? place
        let eased = from + (place - from) * (1 - exp(-step / 0.09))
        center = eased
        return (tilt, eased)
    }

    /// Held still at `place`, as it is turned now: going on, it goes on from
    /// there, its time starting again.
    func hold(place: Double?) -> (tilt: SIMD2<Double>, center: Double?) {
        center = place
        last = nil
        return (tilt, place)
    }
}

private struct GlassLogoEffect: ViewModifier {
    let size: CGFloat
    let y: CGFloat?
    let paused: Bool
    /// Held here (global y) whatever its place, running or not.
    let held: CGFloat?
    /// How far the glass may read past a pixel: its samples are held to
    /// the layer's bounds, so past the screen's size it buys nothing (and a
    /// logo grown past the screen, `LaunchSplash`, would pad its layer far
    /// out).
    private var reach: CGFloat { min(size / 2, 1_000) }
    @State private var tilt = GlassTilt()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var scheme
    private var still: Bool { reduceMotion || paused || scenePhase != .active }

    func body(content: Content) -> some View {
        TimelineView(.animation(paused: still)) { timeline in
            // Paused (covered), it's held at its place, unseen: its time
            // stands still, and an eased center would stay where it first was
            // (above the screen, before its page was laid out), to glide
            // down from there once uncovered.
            let frame = reduceMotion ? (tilt: SIMD2<Double>.zero, center: (held ?? y).map(Double.init))
                : held != nil ? tilt.hold(place: held.map(Double.init))
                : still ? tilt.hold(place: y.map(Double.init)) : tilt.frame(timeline.date, place: y.map(Double.init))
            content.visualEffect { [size, reach, scheme] effect, proxy in
                effect.layerEffect(
                    ShaderLibrary.glassLogo(
                        .float2(proxy.size),
                        .float2(proxy.size.width / 2, frame.center.map { CGFloat($0) - proxy.frame(in: .global).minY } ?? -size),
                        .float(size),
                        .float2(frame.tilt.x, frame.tilt.y),
                        .image(Image("GlassLogoHeight")),
                        .float(scheme == .light ? 1 : 0)
                    ),
                    maxSampleOffset: CGSize(width: reach, height: reach)
                )
            }
        }
        .task(id: still) {
            if still { tilt.stop() } else { tilt.start() }
        }
        .onDisappear { tilt.stop() }
    }
}

extension View {
    /// The Finite logo as glass refracting this view, turning with the phone.
    /// `y` places its center in global coordinates; it waits for one.
    /// `paused` (covered): it holds still, so it draws no frames under what covers it.
    /// `held`: kept at that global y instead, until let go to ease to `y`.
    func glassLogo(size: CGFloat, y: CGFloat?, paused: Bool = false, held: CGFloat? = nil) -> some View {
        modifier(GlassLogoEffect(size: size, y: y, paused: paused, held: held))
    }
    /// The same, its size times `scale`, which animates (a touch's bounce).
    func glassLogo(size: CGFloat, scale: CGFloat, y: CGFloat?, paused: Bool = false, held: CGFloat? = nil) -> some View {
        modifier(ScaledGlassLogo(size: size, scale: scale, y: y, paused: paused, held: held))
    }
}

private struct ScaledGlassLogo: ViewModifier, Animatable {
    let size: CGFloat
    var scale: CGFloat
    let y: CGFloat?
    let paused: Bool
    let held: CGFloat?
    nonisolated var animatableData: CGFloat {
        get { scale }
        set { scale = newValue }
    }
    func body(content: Content) -> some View { content.glassLogo(size: size * scale, y: y, paused: paused, held: held) }
}

/// The app's opening: Home's landscape, still, as the launch screen showed
/// it (`LaunchScreen.storyboard`), while the app reads what it opens on (a
/// few seconds at most), the glass hand in its middle at Home's size from
/// the first frame; then the splash gives way to Home beneath, its logo held
/// there, alike pixel for pixel, and the page comes in around it in steps
/// (`landed`, `LaunchIntro`).
struct LaunchSplash: View {
    let intro: LaunchIntro
    /// What the app opens on is read (or there's nothing to read).
    let ready: Bool
    /// The logo's size, as the page beneath has it, in the screen's middle.
    let logo: CGFloat
    /// Read: the page comes in around the logo.
    let landed: () -> Void
    let done: () -> Void
    @Environment(\.scenePhase) private var scenePhase
    @State private var began = false
    @State private var waited = false
    @State private var leaving = false
    @State private var opacity = 1.0

    var body: some View {
        GeometryReader { proxy in
            // filling the screen as the launch screen and Home do: still
            DesktopWallpaper()
                .glassLogo(size: logo, y: proxy.frame(in: .global).midY)
                .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midY } action: { intro.middle = $0 }
        }
        .ignoresSafeArea()
        .opacity(opacity)
        .allowsHitTesting(!leaving)
        .accessibilityHidden(true)
        // Its time from when the app is active: before, as it starts, no
        // frames are drawn, and a page that came in then was never seen.
        .task(id: scenePhase == .active) {
            guard scenePhase == .active, !began else { return }
            began = true
            // the first read waited for a while at most
            try? await Task.sleep(for: .seconds(2.4))
            waited = true
        }
        .onChange(of: began && (ready || waited), initial: true) { _, go in if go { leave() } }
    }

    private func leave() {
        guard !leaving else { return }
        leaving = true
        landed()
        Task {
            // Home's own logo beneath, where this one is, goes on from here
            // (rising with the keyboard as its composer takes it): a blink
            // of a fade covers the two glasses' slightly different turns
            withAnimation(.easeOut(duration: 0.12)) { opacity = 0 }
            try? await Task.sleep(for: .seconds(0.12))
            done()
        }
    }
}
