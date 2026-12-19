use eframe::egui::{self, Pos2, Rect, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};

pub const INITIAL_SIZE: Vec2 = vec2(1280., 760.);
pub const MIN_SIZE: Vec2 = vec2(875., 560.);
pub const SETTINGS_SIZE: Vec2 = vec2(620., 500.);
pub const SETTINGS_MIN: Vec2 = vec2(320., 240.);

#[derive(Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    monitor: Option<[i32; 2]>,
    normal: Option<Bounds>,
    maximized: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Bounds {
    offset: [f32; 2],
    inner: [f32; 2],
}

impl Placement {
    pub fn capture(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(window) = frame.winit_window() else {
            return;
        };
        let Some(maximized) = ctx.input(|i| window_state(i.viewport())) else {
            return;
        };
        let (Ok(position), Some(monitor)) = (window.outer_position(), window.current_monitor())
        else {
            return;
        };
        let origin = monitor.position();
        let inner = window.inner_size();
        let scale = window.scale_factor() as f32;
        self.remember(
            [origin.x, origin.y],
            pos2(position.x as f32, position.y as f32),
            vec2(inner.width as f32, inner.height as f32),
            scale,
            maximized,
        );
    }

    fn remember(
        &mut self,
        monitor: [i32; 2],
        position: Pos2,
        inner: Vec2,
        scale: f32,
        maximized: bool,
    ) {
        if inner.min_elem() <= 0. {
            return;
        }
        self.monitor = Some(monitor);
        self.maximized = maximized;
        if !maximized {
            // Desktop origins are physical pixels. Offsets and size follow OS scaling, independent of UI zoom.
            let origin = pos2(monitor[0] as f32, monitor[1] as f32);
            self.normal = Some(Bounds {
                offset: ((position - origin) / scale).into(),
                inner: (inner / scale).into(),
            });
        }
    }

    pub fn restore(&self, cc: &eframe::CreationContext<'_>) {
        let (Some(saved), Some(window)) = (self.monitor, cc.winit_window()) else {
            return;
        };
        let Ok(mut position) = window.outer_position() else {
            return;
        };
        let Some(monitor) = window
            .available_monitors()
            .find(|monitor| {
                let origin = monitor.position();
                saved == [origin.x, origin.y]
            })
            .or_else(|| window.current_monitor())
        else {
            return;
        };
        let origin = monitor.position();
        let screen = monitor.size();
        let scale = monitor.scale_factor() as f32;
        let mut size = window.inner_size();
        let outer = window.outer_size();
        let decoration = vec2(
            outer.width.saturating_sub(size.width) as f32,
            outer.height.saturating_sub(size.height) as f32,
        ) / window.scale_factor() as f32;
        let (offset, inner) = self.fit(
            [origin.x, origin.y],
            vec2(screen.width as f32, screen.height as f32) / scale,
            decoration,
        );
        position.x = origin.x.saturating_add((offset.x * scale).round() as i32);
        position.y = origin.y.saturating_add((offset.y * scale).round() as i32);
        window.set_outer_position(position);
        let mut minimum = size;
        minimum.width = (MIN_SIZE.x.min(inner.x) * scale).round() as u32;
        minimum.height = (MIN_SIZE.y.min(inner.y) * scale).round() as u32;
        window.set_min_inner_size(Some(minimum));
        size.width = (inner.x * scale).round() as u32;
        size.height = (inner.y * scale).round() as u32;
        let _ = window.request_inner_size(size);
        if self.maximized {
            window.set_maximized(true);
        }
    }

    fn fit(&self, monitor: [i32; 2], screen: Vec2, decoration: Vec2) -> (Vec2, Vec2) {
        let bounds = self.normal.as_ref().filter(|bounds| {
            Vec2::from(bounds.inner).is_finite() && Vec2::from(bounds.offset).is_finite()
        });
        let available = (screen - decoration).max(Vec2::splat(1.));
        let inner = bounds
            .map_or(INITIAL_SIZE, |b| Vec2::from(b.inner))
            .max(MIN_SIZE)
            .min(available);
        let space = available - inner;
        let offset = bounds
            .filter(|_| self.monitor == Some(monitor))
            .map_or(space * 0.5, |b| Vec2::from(b.offset));
        (offset.clamp(Vec2::ZERO, space), inner)
    }
}

fn window_state(viewport: &egui::ViewportInfo) -> Option<bool> {
    if viewport.minimized == Some(true) || viewport.fullscreen == Some(true) {
        return None;
    }
    viewport.maximized
}

pub fn settings_bounds(frame: &eframe::Frame, pixels_per_point: f32) -> Option<Rect> {
    let window = frame.winit_window()?;
    let monitor = window.current_monitor()?;
    let origin = monitor.position();
    let size = monitor.size();
    let screen = Rect::from_min_size(
        pos2(origin.x as f32, origin.y as f32),
        vec2(size.width as f32, size.height as f32),
    );
    let position = window.outer_position().ok()?;
    let outer = window.outer_size();
    let studio = Rect::from_min_size(
        pos2(position.x as f32, position.y as f32),
        vec2(outer.width as f32, outer.height as f32),
    );
    Some(center_settings(screen, studio, pixels_per_point))
}

fn center_settings(screen: Rect, studio: Rect, pixels_per_point: f32) -> Rect {
    let screen = screen.shrink2(vec2(12., 32.) * pixels_per_point);
    let size = screen
        .size()
        .min(SETTINGS_SIZE * pixels_per_point)
        .max(SETTINGS_MIN * pixels_per_point);
    let position = studio.center() - size * 0.5;
    let position = position.clamp(screen.min, (screen.max - size).max(screen.min));
    Rect::from_min_size(position, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_position_and_size_round_trip_without_ui_zoom() {
        let mut saved = Placement::default();
        let monitor = [-2560, -180];
        saved.remember(monitor, pos2(-2380., -60.), vec2(1650., 1050.), 1.5, false);
        let loaded: Placement = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        assert_eq!(loaded, saved);
        let (offset, inner) = loaded.fit(monitor, vec2(1600., 900.), vec2(16., 40.));
        assert_eq!(offset, vec2(120., 80.));
        assert_eq!(inner, vec2(1100., 700.));
    }

    #[test]
    fn maximized_move_preserves_normal_bounds_and_ignores_minimized_frames() {
        let mut saved = Placement::default();
        saved.remember([0, 0], pos2(20., 80.), vec2(1010., 710.), 1., false);
        saved.remember([-1920, 0], pos2(-1928., -8.), vec2(1920., 1040.), 1., true);
        saved.remember([0, 0], pos2(-32000., -32000.), Vec2::ZERO, 1., false);
        assert!(saved.maximized);
        assert_eq!(saved.monitor, Some([-1920, 0]));
        assert_eq!(
            saved.fit([-1920, 0], vec2(1920., 1080.), Vec2::ZERO),
            (vec2(20., 80.), vec2(1010., 710.))
        );
        let mut viewport = egui::ViewportInfo {
            maximized: Some(false),
            ..Default::default()
        };
        assert_eq!(window_state(&viewport), Some(false));
        viewport.minimized = Some(true);
        assert_eq!(window_state(&viewport), None);
        viewport.minimized = Some(false);
        viewport.fullscreen = Some(true);
        assert_eq!(window_state(&viewport), None);
    }

    #[test]
    fn missing_monitor_or_smaller_desktop_keeps_title_bar_accessible() {
        let mut saved = Placement::default();
        saved.remember([1920, 0], pos2(2720., 600.), vec2(1400., 900.), 1., false);
        let (offset, inner) = saved.fit([0, 0], vec2(1600., 1000.), vec2(16., 40.));
        assert_eq!(offset, vec2(92., 30.));
        assert_eq!(inner, vec2(1400., 900.));
        let (offset, inner) = saved.fit([1920, 0], vec2(1280., 800.), vec2(16., 40.));
        assert_eq!(offset, Vec2::ZERO);
        assert_eq!(inner, vec2(1264., 760.));
    }

    #[test]
    fn settings_center_uses_the_studio_monitor_at_native_scale_times_zoom() {
        let screen = Rect::from_min_size(pos2(-1920., -300.), vec2(1920., 1080.));
        let studio = Rect::from_center_size(pos2(-1100., 200.), vec2(1500., 980.));
        let bounds = center_settings(screen, studio, 1.5);
        assert_eq!(bounds.min, pos2(-1565., -175.));
        assert_eq!(bounds.size(), SETTINGS_SIZE * 1.5);
        let spanning = studio.translate(vec2(980., 200.));
        assert_eq!(
            center_settings(screen, spanning, 1.5).min,
            pos2(-948., -18.)
        );
        let small = Rect::from_min_size(pos2(1920., 0.), vec2(1280., 800.));
        assert!(small.contains_rect(center_settings(small, small, 2.)));
    }
}
