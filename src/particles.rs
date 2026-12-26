use std::{
    ops::Range,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, IntoElement, Pixels, Point, Render, Task, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};

use crate::ui::Theme;

/// Master switch. When false, qSwitch creates no particle entity, schedules no
/// frames and renders the same UI as before.
pub const ENABLED: bool = true;

const RADIUS_RANGE: (f32, f32) = (1.2, 2.8);
const LINES_PARTICLE_CAP: usize = 120;
const SEED: u32 = 0xa5a5_1f3d;

#[derive(Clone, Debug)]
pub struct ParticleConfig {
    pub count: usize,
    pub base_speed: f32,
    pub mouse_radius: f32,
    pub mouse_strength: f32,
    pub damping: f32,
    pub max_fps: f32,
    pub lines: bool,
    pub line_distance: f32,
    pub opacity_range: Range<f32>,
}

impl Default for ParticleConfig {
    fn default() -> Self {
        Self {
            count: 80,
            base_speed: 10.0,
            mouse_radius: 120.0,
            mouse_strength: 500.0,
            damping: 2.4,
            max_fps: 30.0,
            lines: false,
            line_distance: 100.0,
            opacity_range: 0.15..0.35,
        }
    }
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    drift_x: f32,
    drift_y: f32,
    radius: f32,
    opacity: f32,
}

struct Rng(u32);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 17;
        value ^= value << 5;
        self.0 = value;
        value
    }

    fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }
}

pub struct ParticleField {
    particles: Vec<Particle>,
    bounds: Bounds<Pixels>,
    mouse: Option<Point<Pixels>>,
    last_frame: Option<Instant>,
    config: ParticleConfig,
    color: Option<u32>,
    loop_task: Option<Task<()>>,
}

impl ParticleField {
    pub fn new() -> Self {
        let config = ParticleConfig::default();
        Self {
            particles: Vec::with_capacity(config.count),
            bounds: Bounds::default(),
            mouse: None,
            last_frame: None,
            config,
            color: None,
            loop_task: None,
        }
    }

    #[cfg(test)]
    fn with_config(config: ParticleConfig) -> Self {
        Self {
            particles: Vec::with_capacity(config.count),
            bounds: Bounds::default(),
            mouse: None,
            last_frame: None,
            config,
            color: None,
            loop_task: None,
        }
    }

    pub fn with_color_and_count(mut self, color: u32, count: usize) -> Self {
        self.config.count = count;
        self.color = Some(color);
        self
    }

    pub fn set_mouse(&mut self, position: Option<Point<Pixels>>) {
        self.mouse = position;
    }

    fn set_bounds(&mut self, bounds: Bounds<Pixels>) {
        let size_changed = self.bounds.size != bounds.size;
        let old_width = self.bounds.size.width.as_f32();
        let old_height = self.bounds.size.height.as_f32();
        self.bounds = bounds;
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        if self.particles.is_empty() {
            self.populate(width, height);
        } else if size_changed {
            for particle in &mut self.particles {
                if old_width > 0.0 && old_height > 0.0 {
                    particle.x = (particle.x * width / old_width).rem_euclid(width);
                    particle.y = (particle.y * height / old_height).rem_euclid(height);
                } else {
                    particle.x = particle.x.rem_euclid(width);
                    particle.y = particle.y.rem_euclid(height);
                }
            }
        }
    }

    fn populate(&mut self, width: f32, height: f32) {
        let count = if self.config.lines {
            self.config.count.min(LINES_PARTICLE_CAP)
        } else {
            self.config.count
        };
        let opacity_start = self.config.opacity_range.start.clamp(0.0, 1.0);
        let opacity_end = self.config.opacity_range.end.clamp(0.0, 1.0);
        let opacity_range = (
            opacity_start.min(opacity_end),
            opacity_start.max(opacity_end),
        );
        let mut rng = Rng(SEED);
        for _ in 0..count {
            let angle = rng.range(0.0, std::f32::consts::TAU);
            let speed = self.config.base_speed * rng.range(0.4, 1.0);
            let vx = angle.cos() * speed;
            let vy = angle.sin() * speed;
            self.particles.push(Particle {
                x: rng.range(0.0, width),
                y: rng.range(0.0, height),
                vx,
                vy,
                drift_x: vx,
                drift_y: vy,
                radius: rng.range(RADIUS_RANGE.0, RADIUS_RANGE.1),
                opacity: rng.range(opacity_range.0, opacity_range.1),
            });
        }
    }

    fn advance(&mut self) {
        let now = Instant::now();
        if let Some(last_frame) = self.last_frame {
            self.step(now.duration_since(last_frame).as_secs_f32());
        }
        self.last_frame = Some(now);
    }

    fn step(&mut self, dt: f32) {
        let width = self.bounds.size.width.as_f32();
        let height = self.bounds.size.height.as_f32();
        if self.particles.is_empty() || width <= 0.0 || height <= 0.0 || dt <= 0.0 {
            return;
        }
        // A paused window can resume with a large elapsed time; cap the step so
        // particles never jump far on the first frame back.
        let dt = dt.min(0.1);
        let origin = self.bounds.origin;
        let mouse = self.mouse.map(|position| {
            (
                (position.x - origin.x).as_f32(),
                (position.y - origin.y).as_f32(),
            )
        });
        let mouse_radius_sq = self.config.mouse_radius * self.config.mouse_radius;
        let damping = 1.0 - (-self.config.damping * dt).exp();
        for particle in &mut self.particles {
            if let Some((mouse_x, mouse_y)) = mouse {
                let dx = particle.x - mouse_x;
                let dy = particle.y - mouse_y;
                let dist_sq = dx * dx + dy * dy;
                if dist_sq > 0.0001 && dist_sq < mouse_radius_sq {
                    let dist = dist_sq.sqrt();
                    let falloff = 1.0 - dist / self.config.mouse_radius;
                    let push = self.config.mouse_strength * falloff * dt / dist;
                    particle.vx += dx * push;
                    particle.vy += dy * push;
                }
            }
            particle.vx += (particle.drift_x - particle.vx) * damping;
            particle.vy += (particle.drift_y - particle.vy) * damping;
            particle.x += particle.vx * dt;
            particle.y += particle.vy * dt;
            particle.x = particle.x.rem_euclid(width);
            particle.y = particle.y.rem_euclid(height);
        }
    }

    fn start_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let interval = Duration::from_secs_f32(1.0 / self.config.max_fps.clamp(1.0, 240.0));
        self.loop_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_running = cx.update(|window, cx| {
                    if !window.is_window_active() || !window.is_visible() {
                        return true;
                    }
                    this.update(cx, |field, cx| {
                        field.advance();
                        cx.notify();
                    })
                    .is_ok()
                });
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn paint(&self, window: &mut Window, bounds: Bounds<Pixels>) {
        if self.particles.is_empty() {
            return;
        }
        let theme = Theme::from_window(window);
        let color = rgb(self.color.unwrap_or(theme.accent));
        let origin = bounds.origin;
        if self.config.lines {
            let max_distance = self.config.line_distance;
            let max_sq = max_distance * max_distance;
            for (index, first) in self.particles.iter().enumerate() {
                for second in &self.particles[index + 1..] {
                    let dx = first.x - second.x;
                    let dy = first.y - second.y;
                    let dist_sq = dx * dx + dy * dy;
                    if dist_sq >= max_sq {
                        continue;
                    }
                    let opacity = (1.0 - dist_sq / max_sq) * 0.18;
                    let mut builder = gpui::PathBuilder::stroke(px(1.));
                    builder.move_to(point(origin.x + px(first.x), origin.y + px(first.y)));
                    builder.line_to(point(origin.x + px(second.x), origin.y + px(second.y)));
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, color.opacity(opacity));
                    }
                }
            }
        }
        for particle in &self.particles {
            let diameter = particle.radius * 2.0;
            let top_left = point(
                origin.x + px(particle.x - particle.radius),
                origin.y + px(particle.y - particle.radius),
            );
            let quad = fill(
                Bounds::new(top_left, size(px(diameter), px(diameter))),
                color.opacity(particle.opacity),
            )
            .corner_radii(px(particle.radius));
            window.paint_quad(quad);
        }
    }
}

impl Render for ParticleField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loop_task.is_none() {
            self.start_loop(window, cx);
        }
        let prepaint_entity = cx.weak_entity();
        let paint_entity = cx.weak_entity();
        div().absolute().inset_0().overflow_hidden().child(
            canvas(
                move |bounds, _window, cx| {
                    let _ = prepaint_entity.update(cx, |field, _| field.set_bounds(bounds));
                },
                move |bounds, (), window, cx| {
                    let _ = paint_entity.read_with(cx, |field, _| field.paint(window, bounds));
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed_field(config: ParticleConfig) -> ParticleField {
        let mut field = ParticleField::with_config(config);
        field.set_bounds(Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.))));
        field
    }

    #[test]
    fn sidebar_density_keeps_the_existing_motion_configuration() {
        let field = ParticleField::new().with_color_and_count(0xf26b1d, 24);
        assert_eq!(field.color, Some(0xf26b1d));
        assert_eq!(field.config.count, 24);
        assert_eq!(field.config.max_fps, 30.0);
        assert_eq!(field.config.opacity_range, 0.15..0.35);
    }

    #[test]
    fn defaults_match_the_low_cost_configuration() {
        let config = ParticleConfig::default();
        assert_eq!(config.count, 80);
        assert_eq!(config.max_fps, 30.0);
        assert!(!config.lines);
        assert_eq!(config.opacity_range, 0.15..0.35);
        let field = placed_field(config);
        assert_eq!(field.particles.len(), 80);
        assert!(field.particles.iter().all(|particle| {
            particle.x >= 0.0
                && particle.x < 100.0
                && particle.y >= 0.0
                && particle.y < 100.0
                && particle.opacity >= 0.15
                && particle.opacity <= 0.35
        }));
    }

    #[test]
    fn resizing_rescales_particles_across_new_bounds() {
        let mut field = placed_field(ParticleConfig {
            count: 1,
            base_speed: 0.0,
            ..Default::default()
        });
        field.particles[0].x = 50.0;
        field.particles[0].y = 75.0;
        field.set_bounds(Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.))));
        assert_eq!(field.particles[0].x, 100.0);
        assert_eq!(field.particles[0].y, 150.0);
    }

    #[test]
    fn particles_wrap_at_the_edges() {
        let mut field = placed_field(ParticleConfig {
            count: 1,
            base_speed: 0.0,
            ..Default::default()
        });
        field.particles[0] = Particle {
            x: 99.0,
            y: 99.5,
            vx: 20.0,
            vy: 20.0,
            drift_x: 20.0,
            drift_y: 20.0,
            radius: 1.5,
            opacity: 0.2,
        };
        field.step(0.1);
        let particle = &field.particles[0];
        assert!(particle.x >= 0.0 && particle.x < 2.0, "{}", particle.x);
        assert!(particle.y >= 0.0 && particle.y < 2.0, "{}", particle.y);
    }

    #[test]
    fn mouse_push_falls_off_and_damping_returns_to_drift() {
        let mut field = placed_field(ParticleConfig {
            count: 1,
            base_speed: 0.0,
            damping: 2.4,
            mouse_radius: 100.0,
            mouse_strength: 300.0,
            ..Default::default()
        });
        field.particles[0] = Particle {
            x: 50.0,
            y: 50.0,
            vx: 0.0,
            vy: 0.0,
            drift_x: 0.0,
            drift_y: 0.0,
            radius: 1.5,
            opacity: 0.2,
        };
        field.set_mouse(Some(point(px(40.), px(50.))));
        field.step(0.05);
        assert!(field.particles[0].vx > 0.0);
        field.set_mouse(Some(point(px(500.), px(500.))));
        field.particles[0].vx = 0.0;
        field.step(0.05);
        assert_eq!(field.particles[0].vx, 0.0);

        field.particles[0].x = 50.0;
        field.set_mouse(Some(point(px(40.), px(50.))));
        field.step(0.05);
        let pushed = field.particles[0].vx;
        assert!(pushed > 0.0);
        field.set_mouse(None);
        let mut previous = pushed;
        for _ in 0..20 {
            field.step(0.05);
            assert!(field.particles[0].vx.abs() < previous.abs());
            previous = field.particles[0].vx;
        }
        assert!(previous.abs() < pushed.abs() * 0.1);
    }
}
