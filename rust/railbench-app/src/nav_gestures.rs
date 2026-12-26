//! Shared scroll-wheel, trackpad and pinch navigation classifier.
//!
//! Mouse wheels zoom on every platform. On macOS, trackpads and the Magic Mouse report precise
//! `Point` deltas, which pan, optionally orbit (Option) or zoom (Ctrl/Cmd). Pinch gestures zoom,
//! as does Ctrl/Cmd+wheel (how Windows reports a touchpad pinch).

use eframe::egui;

/// A pause this long (seconds) ends a scroll gesture; the next event starts a new one.
const GESTURE_IDLE_SECS: f64 = 0.15;

#[derive(Clone, Copy, PartialEq, Debug)]
enum ScrollAction {
    Ignore,
    Pan,
    Orbit,
    Zoom,
}

/// The scroll in progress. It keeps its action until a pause, so releasing a modifier during
/// momentum or egui's smoothing does not turn it into something else. Pressing one does.
#[derive(Clone, Copy)]
struct ScrollGesture {
    action: ScrollAction,
    precise: bool,
    hovered: bool,
    modifiers: egui::Modifiers,
    last_event_time: f64,
}

impl ScrollGesture {
    /// Whether a scroll event at `time` belongs to this gesture rather than starting a new one.
    fn continues(&self, precise: bool, m: egui::Modifiers, hovered: bool, time: f64) -> bool {
        let old = self.modifiers;
        let pressed = (m.alt && !old.alt)
            || (m.shift && !old.shift)
            || (m.ctrl && !old.ctrl)
            || (m.mac_cmd && !old.mac_cmd);
        // Wheel notches have no momentum, so turning the wheel while entering the view works.
        let wheel_entered = !precise && hovered && !self.hovered;
        self.precise == precise
            && !pressed
            && !wheel_entered
            && time - self.last_event_time < GESTURE_IDLE_SECS
    }
}

fn action_for(
    precise: bool,
    m: egui::Modifiers,
    brush_mode: bool,
    allow_orbit: bool,
    hovered: bool,
) -> ScrollAction {
    let brush_modifier = m.shift || m.ctrl || m.command || m.mac_cmd;
    if !hovered || (brush_mode && brush_modifier) {
        ScrollAction::Ignore
    } else if !precise {
        ScrollAction::Zoom
    } else if m.shift {
        ScrollAction::Ignore
    } else if m.ctrl || m.mac_cmd {
        ScrollAction::Zoom
    } else if allow_orbit && m.alt {
        ScrollAction::Orbit
    } else {
        ScrollAction::Pan
    }
}

/// Navigation deltas extracted for a single frame of scroll and pinch input.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NavInput {
    /// Screen-space pan delta from precise scrolling.
    pub pan: egui::Vec2,
    /// Screen-space orbit delta from Option + precise scrolling (only when `allow_orbit` is true).
    pub orbit: egui::Vec2,
    /// Vertical scroll delta from non-precise wheel scrolling (`0.0` when not zooming by wheel).
    pub wheel_y: f32,
    /// Multiplicative magnification (> 1.0 zooms in) from pinch, Ctrl/Cmd+scroll, and `zoom_delta`.
    pub zoom_magnification: f32,
}

impl Default for NavInput {
    fn default() -> Self {
        Self {
            pan: egui::Vec2::ZERO,
            orbit: egui::Vec2::ZERO,
            wheel_y: 0.0,
            zoom_magnification: 1.0,
        }
    }
}

impl NavInput {
    /// Combined multiplicative zoom factor (> 1.0 zooms in) for 2D viewports.
    pub(crate) fn zoom_factor_2d(self) -> f32 {
        let wheel = if self.wheel_y.abs() > 0.01 {
            (1.0 + self.wheel_y * 0.0018).clamp(0.75, 1.35)
        } else {
            1.0
        };
        wheel * self.zoom_magnification
    }
}

fn valid_magnification(m: f32) -> f32 {
    if m.is_finite() && m > 0.0 {
        m
    } else {
        1.0
    }
}

/// Reads this frame's scroll and pinch input for a viewport identified by `gesture_id`.
/// Call it every frame, hovered or not, so that scrolls started over another panel are recognized.
pub(crate) fn read_scroll_and_pinch(
    ctx: &egui::Context,
    gesture_id: egui::Id,
    brush_mode: bool,
    allow_orbit: bool,
    hovered: bool,
) -> NavInput {
    // Only macOS pairs precise scrolling with pinch; elsewhere (Wayland) scrolling keeps zooming.
    read_scroll_and_pinch_with(
        ctx,
        gesture_id,
        brush_mode,
        allow_orbit,
        hovered,
        cfg!(target_os = "macos"),
    )
}

pub(crate) fn read_scroll_and_pinch_with(
    ctx: &egui::Context,
    gesture_id: egui::Id,
    brush_mode: bool,
    allow_orbit: bool,
    hovered: bool,
    trackpad_navigation: bool,
) -> NavInput {
    let mut gesture = ctx.data(|d| d.get_temp::<ScrollGesture>(gesture_id));
    let mut precise_delta = egui::Vec2::ZERO;
    let mut pinch = 1.0_f32;

    let (wheel_y, wheel_zoom) = ctx.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::MouseWheel { unit, delta, modifiers } => {
                    let precise = trackpad_navigation && *unit == egui::MouseWheelUnit::Point;
                    let action = match gesture {
                        Some(g) if g.continues(precise, *modifiers, hovered, i.time) => g.action,
                        _ => action_for(precise, *modifiers, brush_mode, allow_orbit, hovered),
                    };
                    gesture = Some(ScrollGesture {
                        action,
                        precise,
                        hovered,
                        modifiers: *modifiers,
                        last_event_time: i.time,
                    });
                    if precise {
                        precise_delta += *delta;
                    }
                }
                egui::Event::Zoom(factor) => pinch *= *factor,
                _ => {}
            }
        }
        // egui's own zoom factor covers Ctrl/Cmd+wheel, but also pinches (handled above) and
        // touchscreens, where the first finger already drags the view.
        let zoom = if i.multi_touch().is_some() { 1.0 } else { i.zoom_delta() / pinch };
        (i.smooth_scroll_delta.y, zoom)
    });
    if let Some(g) = gesture {
        ctx.data_mut(|d| d.insert_temp(gesture_id, g));
    }
    if !hovered {
        return NavInput::default();
    }

    let mut out = NavInput::default();
    match gesture {
        Some(ScrollGesture { action, precise: true, .. }) => match action {
            ScrollAction::Ignore => {}
            ScrollAction::Pan => out.pan = precise_delta,
            ScrollAction::Orbit => out.orbit = precise_delta,
            ScrollAction::Zoom => {
                out.zoom_magnification *= valid_magnification((precise_delta.y / 200.0).exp());
            }
        },
        Some(ScrollGesture { action: ScrollAction::Zoom, precise: false, .. }) => {
            out.wheel_y = wheel_y;
            out.zoom_magnification *= valid_magnification(wheel_zoom);
        }
        _ => {}
    }
    out.zoom_magnification *= valid_magnification(pinch);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{vec2, Event, Modifiers, MouseWheelUnit, Vec2};
    use MouseWheelUnit::{Line, Point};

    struct Sim2D {
        ctx: egui::Context,
        time: f64,
        brush: bool,
        hovered: bool,
        mac: bool,
    }

    impl Sim2D {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                time: 1.0,
                brush: false,
                hovered: true,
                mac: true,
            }
        }

        fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) -> NavInput {
            self.time += 1.0 / 60.0;
            let input =
                egui::RawInput { events, modifiers, time: Some(self.time), ..Default::default() };
            let mut out = NavInput::default();
            let (brush, hovered, mac) = (self.brush, self.hovered, self.mac);
            let _ = self.ctx.run(input, |ctx| {
                out = read_scroll_and_pinch_with(
                    ctx,
                    egui::Id::new("test_2d_scroll_gesture"),
                    brush,
                    false,
                    hovered,
                    mac,
                );
            });
            out
        }

        fn scroll(&mut self, unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> NavInput {
            self.frame(vec![Event::MouseWheel { unit, delta, modifiers }], modifiers)
        }
    }

    #[test]
    fn trackpad_scroll_and_option_scroll_pan_in_2d() {
        for m in [Modifiers::NONE, Modifiers::ALT] {
            let mut s = Sim2D::new();
            let nav = s.scroll(Point, vec2(12.0, -8.0), m);
            assert_eq!(nav.pan, vec2(12.0, -8.0));
            assert_eq!(nav.orbit, Vec2::ZERO);
            assert_eq!(nav.zoom_factor_2d(), 1.0);
        }
    }

    #[test]
    fn ctrl_or_cmd_trackpad_scroll_and_pinch_zoom_in_2d() {
        for m in [Modifiers::MAC_CMD, Modifiers::CTRL] {
            let mut s = Sim2D::new();
            let nav = s.scroll(Point, vec2(0.0, 40.0), m);
            assert_eq!(nav.pan, Vec2::ZERO);
            assert!(nav.zoom_factor_2d() > 1.0);
            let momentum = s.scroll(Point, vec2(0.0, 10.0), Modifiers::NONE);
            assert_eq!(momentum.pan, Vec2::ZERO);
            assert!(momentum.zoom_factor_2d() > 1.0);
        }

        let mut s = Sim2D { brush: true, ..Sim2D::new() };
        let nav = s.frame(vec![Event::Zoom(1.25)], Modifiers::NONE);
        assert!((nav.zoom_factor_2d() - 1.25).abs() < 1e-5);
    }

    #[test]
    fn brush_modifiers_block_camera_movement_even_after_release() {
        for m in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::MAC_CMD] {
            for (unit, y) in [(Point, 40.0), (Line, 1.0)] {
                let mut s = Sim2D { brush: true, ..Sim2D::new() };
                let nav = s.scroll(unit, vec2(0.0, y), m);
                assert_eq!(nav.pan, Vec2::ZERO, "{m:?} {unit:?}");
                assert_eq!(nav.zoom_factor_2d(), 1.0, "{m:?} {unit:?}");
                let momentum = s.scroll(unit, vec2(0.0, y), Modifiers::NONE);
                assert_eq!(momentum.pan, Vec2::ZERO, "{m:?} {unit:?} momentum");
                assert_eq!(momentum.zoom_factor_2d(), 1.0, "{m:?} {unit:?} momentum");
            }
        }
    }

    #[test]
    fn precise_scroll_keeps_zooming_outside_macos() {
        let mut s = Sim2D { mac: false, ..Sim2D::new() };
        let nav = s.scroll(Point, vec2(5.0, 40.0), Modifiers::NONE);
        assert_eq!(nav.pan, Vec2::ZERO);
        assert!(nav.zoom_factor_2d() > 1.0);
    }

    #[test]
    fn unhovered_scroll_momentum_is_ignored_in_2d() {
        let mut s = Sim2D { hovered: false, ..Sim2D::new() };
        assert_eq!(s.scroll(Point, vec2(0.0, 40.0), Modifiers::NONE).pan, Vec2::ZERO);
        s.hovered = true;
        let nav = s.scroll(Point, vec2(0.0, 40.0), Modifiers::NONE);
        assert_eq!(nav.pan, Vec2::ZERO);
        assert_eq!(nav.zoom_factor_2d(), 1.0);
    }

    #[test]
    fn zero_pinch_does_not_produce_nan_or_inf() {
        let mut s = Sim2D::new();
        let nav = s.frame(vec![Event::Zoom(0.0)], Modifiers::NONE);
        assert!(nav.zoom_factor_2d().is_finite());
        assert_eq!(nav.zoom_factor_2d(), 1.0);
    }
}
