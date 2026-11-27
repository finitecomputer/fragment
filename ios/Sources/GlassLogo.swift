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
}

private struct GlassLogoEffect: ViewModifier {
    let size: CGFloat
    let y: CGFloat?
    let paused: Bool
    /// How far the glass may read past a pixel: its samples are held to
    /// the layer's bounds, so past the screen's size it buys nothing (and a
    /// logo grown past the screen, `LaunchSplash`, would pad its layer far
    /// out).
    private var reach: CGFloat { min(size / 2, 1_000) }
    @State private var tilt = GlassTilt()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    private var still: Bool { reduceMotion || paused || scenePhase != .active }

    func body(content: Content) -> some View {
        TimelineView(.animation(paused: still)) { timeline in
            let frame = reduceMotion ? (tilt: SIMD2<Double>.zero, center: y.map(Double.init)) : tilt.frame(timeline.date, place: y.map(Double.init))
            content.visualEffect { [size, reach] effect, proxy in
                effect.layerEffect(
                    ShaderLibrary.glassLogo(
                        .float2(proxy.size),
                        .float2(proxy.size.width / 2, frame.center.map { CGFloat($0) - proxy.frame(in: .global).minY } ?? -size),
                        .float(size),
                        .float2(frame.tilt.x, frame.tilt.y),
                        .image(Image("GlassLogoHeight"))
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
    func glassLogo(size: CGFloat, y: CGFloat?, paused: Bool = false) -> some View {
        modifier(GlassLogoEffect(size: size, y: y, paused: paused))
    }
}

/// The app's opening: Home's landscape, as the launch screen showed it,
/// while the app reads what it opens on (a few seconds at most); then a tiny
/// glass hand grows into it, to the size and place Home's own has (read, so
/// that place no longer moves), and the splash gives way to Home beneath,
/// alike pixel for pixel, as the page around the logo pops in (`landed`).
/// With Reduce Motion the hand is there at once, and the splash fades.
struct LaunchSplash: View {
    /// What the app opens on is read (or there's nothing to read).
    let ready: Bool
    /// The logo's size and center on screen, as the page beneath has it
    /// (none yet: the screen's middle).
    let logo: CGFloat
    let y: CGFloat?
    /// The logo has landed: the page around it comes in.
    let landed: () -> Void
    let done: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var size: CGFloat = 6
    /// The landscape's scale: from the launch screen's (its image a fixed
    /// 960 points tall, `LaunchWallpaper`), settling to Home's fill.
    @State private var scale: CGFloat?
    @State private var began = false
    @State private var waited = false
    @State private var growing = false
    @State private var leaving = false
    @State private var opacity = 1.0

    var body: some View {
        GeometryReader { proxy in
            // the landscape drawn here, not `DesktopWallpaper`: that one
            // places itself by where it is on screen, which a scale moves
            ZStack {
                Image("DesktopWallpaper").resizable().scaledToFill()
                    .frame(width: proxy.size.width, height: proxy.size.height)
                    .scaleEffect(scale ?? Self.launchScale(proxy.size.height))
            }
            .frame(width: proxy.size.width, height: proxy.size.height).clipped()
            .modifier(GrowingLogo(size: size, y: y ?? proxy.frame(in: .global).midY))
        }
        .ignoresSafeArea()
        .opacity(opacity)
        .allowsHitTesting(!leaving)
        .accessibilityHidden(true)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
            if scale == nil { scale = Self.launchScale(height) }
        }
        // Its time from when the app is active: before, as it starts, no
        // frames are drawn, and a hand that grew then was never seen.
        .task(id: scenePhase == .active) {
            guard scenePhase == .active, !began else { return }
            began = true
            try? await Task.sleep(for: .seconds(0.1))
            withAnimation(reduceMotion ? nil : .easeOut(duration: 1.0)) { scale = 1 }
            // the first read waited for a while at most
            try? await Task.sleep(for: .seconds(2.4))
            waited = true
        }
        .onChange(of: began && (ready || waited), initial: true) { _, go in if go { grow() } }
    }

    private func grow() {
        guard !growing else { return }
        growing = true
        Task {
            withAnimation(reduceMotion ? nil : .spring(duration: 0.9, bounce: 0.3)) { size = logo }
            try? await Task.sleep(for: .seconds(reduceMotion ? 0.2 : 0.75))
            leave()
        }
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

    /// The launch image's scale over Home's fill, for a screen `height` tall.
    private static func launchScale(_ height: CGFloat) -> CGFloat { max(1, 960 / max(height, 1)) }
}

/// The glass logo at a size that animates.
private struct GrowingLogo: ViewModifier, Animatable {
    var size: CGFloat
    let y: CGFloat
    nonisolated var animatableData: CGFloat {
        get { size }
        set { size = newValue }
    }
    func body(content: Content) -> some View { content.glassLogo(size: size, y: y) }
}
