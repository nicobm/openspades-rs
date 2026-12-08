//! Damage feedback and the death/limbo screen.
//!
//! [`DamageFeedback`] owns the short-lived visual state that follows combat:
//!
//! * a hurt vignette whose strength decays over time, driven by the amount of
//!   damage the local player just took,
//! * a hit marker shown for a fraction of a second when the local player lands
//!   a hit,
//! * the death/limbo screen with a title, an optional killer hint, a
//!   caller-provided respawn countdown and a dark vignette.
//!
//! Everything is painted procedurally into an [`osp_core::bitmap::Bitmap`];
//! no assets are read at run time. The app owns the timing: it calls
//! [`DamageFeedback::tick`] with the frame delta and
//! [`DamageFeedback::draw_death_screen`] with the remaining respawn seconds.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

/// How much a full 100-point hit raises the hurt level.
const HURT_DAMAGE_SCALE: f32 = 100.0;
/// Hurt levels lost per second when no new damage arrives.
const HURT_DECAY_PER_SECOND: f32 = 1.1;

/// Decaying hurt vignette, hit marker and death/limbo painter.
#[derive(Debug, Clone)]
pub struct DamageFeedback {
    pub font: BitmapFont,
    /// Current hurt level in `0.0..=1.0`.
    hurt: f32,
    /// Hurt levels lost per second.
    pub hurt_decay: f32,
    /// Seconds the hit marker stays visible.
    pub hit_marker_duration: f32,
    /// Seconds left on the hit marker.
    hit_marker: f32,
    /// Death screen heading. Empty means "YOU DIED".
    pub title: String,
    killer: Option<String>,
    pub hurt_color: Color,
    pub marker_color: Color,
    pub death_text: Color,
    pub death_hint: Color,
    pub death_background: Color,
}

impl Default for DamageFeedback {
    fn default() -> Self {
        Self {
            font: BitmapFont::new(),
            hurt: 0.0,
            hurt_decay: HURT_DECAY_PER_SECOND,
            hit_marker_duration: 0.28,
            hit_marker: 0.0,
            title: String::from("YOU DIED"),
            killer: None,
            hurt_color: Color::rgb(200, 25, 25),
            marker_color: Color::rgb(255, 240, 215),
            death_text: Color::rgb(235, 60, 60),
            death_hint: Color::rgb(205, 205, 205),
            death_background: Color::rgba(6, 2, 4, 175),
        }
    }
}

impl DamageFeedback {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    /// Current hurt level in `0.0..=1.0`.
    pub fn hurt(&self) -> f32 {
        self.hurt
    }

    /// Adds damage measured in health points (100 points fill the ring).
    pub fn trigger_hurt(&mut self, damage: f32) {
        if !damage.is_finite() || damage <= 0.0 {
            return;
        }
        let amount = damage / HURT_DAMAGE_SCALE;
        self.hurt = (self.hurt + amount).clamp(0.0, 1.0);
    }

    /// Replaces the hurt level directly, for callers that already normalise.
    pub fn set_hurt(&mut self, level: f32) {
        self.hurt = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Arms the hit marker for [`Self::hit_marker_duration`] seconds.
    pub fn trigger_hit_marker(&mut self) {
        self.hit_marker = self.hit_marker_duration.max(0.01);
    }

    /// Remaining hit-marker time in seconds.
    pub fn hit_marker_remaining(&self) -> f32 {
        self.hit_marker
    }

    /// Whether the hit marker is currently visible.
    pub fn hit_marker_visible(&self) -> bool {
        self.hit_marker > 0.0
    }

    /// Hit-marker opacity in `0.0..=1.0`, used by the painter and tests.
    pub fn hit_marker_alpha(&self) -> f32 {
        if self.hit_marker_duration <= 0.0 {
            return 0.0;
        }
        (self.hit_marker / self.hit_marker_duration).clamp(0.0, 1.0)
    }

    /// Optional "killed by" hint shown on the death screen.
    pub fn killer(&self) -> Option<&str> {
        self.killer.as_deref()
    }

    pub fn set_killer(&mut self, killer: Option<impl Into<String>>) {
        self.killer = killer.map(Into::into).map(|name| name.trim().to_owned());
        if self.killer.as_deref().is_some_and(str::is_empty) {
            self.killer = None;
        }
    }

    /// Clears the transient combat state (hurt, hit marker and killer hint).
    pub fn clear(&mut self) {
        self.hurt = 0.0;
        self.hit_marker = 0.0;
        self.killer = None;
    }

    /// Advances the hurt decay and the hit-marker timer.
    pub fn tick(&mut self, delta_seconds: f32) {
        let delta = if delta_seconds.is_finite() {
            delta_seconds.max(0.0)
        } else {
            0.0
        };
        self.hurt = (self.hurt - self.hurt_decay * delta).max(0.0);
        self.hit_marker = (self.hit_marker - delta).max(0.0);
    }

    /// Paints the hurt vignette and hit marker (but not the death screen).
    pub fn draw(&self, bitmap: &mut Bitmap) {
        self.draw_hurt(bitmap);
        self.draw_hit_marker(bitmap);
    }

    /// Paints the decaying red vignette and a thin hurt ring.
    pub fn draw_hurt(&self, bitmap: &mut Bitmap) {
        let intensity = self.hurt.clamp(0.0, 1.0);
        if intensity <= 0.0 {
            return;
        }
        let width = bitmap.width() as i32;
        let height = bitmap.height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }

        // Edge bands: strongest at the screen border, fading inward.
        let max_alpha = (intensity * 185.0).round() as u8;
        let bands = (6.0 + intensity * 38.0).round() as i32;
        let color = self.hurt_color;
        let mut thickness = 0;
        for i in 0..bands {
            let inset = i;
            let rect = Rect::new(inset, inset, width - inset * 2, height - inset * 2);
            if rect.width <= 0 || rect.height <= 0 {
                break;
            }
            let falloff = 1.0 - i as f32 / bands as f32;
            let alpha = (max_alpha as f32 * falloff * falloff).round() as u8;
            if alpha == 0 {
                continue;
            }
            draw::stroke_rect(bitmap, rect, color.with_alpha(alpha), 1);
            thickness = inset;
        }

        // A darker red pulse just inside the vignette reads as a "ring".
        let ring_alpha = (intensity * 150.0).round() as u8;
        if ring_alpha > 0 {
            self.draw_hurt_ring(bitmap, width, height, thickness, ring_alpha);
        }
    }

    fn draw_hurt_ring(&self, bitmap: &mut Bitmap, width: i32, height: i32, inset: i32, alpha: u8) {
        let min_dim = width.min(height);
        if min_dim <= 4 {
            return;
        }
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;
        let radius = ((min_dim as f32 / 2.0) - inset as f32 - 4.0).max(2.0);
        let thickness = (1.0 + self.hurt.clamp(0.0, 1.0) * 2.0).round() as i32;
        let steps = (min_dim * 4).clamp(96, 720);
        let color = self.hurt_color.with_alpha(alpha);
        for step in 0..steps {
            let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let x = center_x + cos * radius;
            let y = center_y + sin * radius;
            for offset in 0..thickness {
                draw::blend_pixel(bitmap, x as i32, y as i32 + offset, color);
            }
        }
    }

    /// Paints four short diagonal ticks around the crosshair.
    pub fn draw_hit_marker(&self, bitmap: &mut Bitmap) {
        let alpha = self.hit_marker_alpha();
        if alpha <= 0.0 {
            return;
        }
        let width = bitmap.width() as i32;
        let height = bitmap.height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }
        let center_x = width / 2;
        let center_y = height / 2;
        let color = self.marker_color.with_alpha((alpha * 235.0).round() as u8);
        let gap = 5;
        let length = 6;
        for i in 0..length {
            let offset = gap + i;
            draw::blend_pixel(bitmap, center_x + offset, center_y + offset, color);
            draw::blend_pixel(bitmap, center_x - offset, center_y + offset, color);
            draw::blend_pixel(bitmap, center_x + offset, center_y - offset, color);
            draw::blend_pixel(bitmap, center_x - offset, center_y - offset, color);
            // A second pixel per arm keeps the marker legible at 1x scale.
            draw::blend_pixel(bitmap, center_x + offset + 1, center_y + offset, color);
            draw::blend_pixel(bitmap, center_x - offset - 1, center_y + offset, color);
            draw::blend_pixel(bitmap, center_x + offset + 1, center_y - offset, color);
            draw::blend_pixel(bitmap, center_x - offset - 1, center_y - offset, color);
        }
    }

    /// Paints the death/limbo screen over whatever the HUD already drew.
    ///
    /// `respawn_seconds` is the remaining time before respawn, supplied by the
    /// caller. Zero or a negative value means the respawn is imminent and the
    /// screen shows a "respawning" hint instead of a countdown.
    pub fn draw_death_screen(&self, bitmap: &mut Bitmap, respawn_seconds: f32) {
        let width = bitmap.width() as i32;
        let height = bitmap.height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }

        // Dark veil plus a vignette that is heaviest at the screen edges.
        draw::fill_rect(
            bitmap,
            Rect::new(0, 0, width, height),
            self.death_background,
        );
        let bands = 24;
        for i in 0..bands {
            let rect = Rect::new(i, i, width - i * 2, height - i * 2);
            if rect.width <= 0 || rect.height <= 0 {
                break;
            }
            let falloff = 1.0 - i as f32 / bands as f32;
            let alpha = (falloff * falloff * 90.0).round() as u8;
            if alpha > 0 {
                draw::stroke_rect(bitmap, rect, Color::rgba(0, 0, 0, alpha), 1);
            }
        }

        let title = if self.title.trim().is_empty() {
            "YOU DIED"
        } else {
            self.title.trim()
        };
        let title_font = BitmapFont::with_scale((self.font.scale() + 1).clamp(1, 3));
        let (title_width, title_height) = title_font.measure_text(title);
        let mut y = height / 2 - title_height as i32;
        title_font.draw_text(
            bitmap,
            (width - title_width as i32) / 2,
            y,
            title,
            self.death_text,
        );
        y += title_height as i32 + 6;

        // A short rule under the title.
        let rule_width = (title_width as i32).max(80).min(width - 40);
        draw::fill_rect(
            bitmap,
            Rect::new((width - rule_width) / 2, y, rule_width, 1),
            Color::rgba(210, 70, 70, 160),
        );
        y += 10;

        if let Some(killer) = &self.killer {
            let hint = format!("KILLED BY {killer}");
            let (hint_width, hint_height) = self.font.measure_text(&hint);
            self.font.draw_text(
                bitmap,
                (width - hint_width as i32) / 2,
                y,
                &hint,
                self.death_hint,
            );
            y += hint_height as i32 + 8;
        }

        let countdown = if respawn_seconds.is_finite() && respawn_seconds > 0.0 {
            format!("RESPAWN IN {}", respawn_seconds.ceil() as u32)
        } else {
            "RESPAWNING...".to_owned()
        };
        let (count_width, count_height) = self.font.measure_text(&countdown);
        self.font.draw_text(
            bitmap,
            (width - count_width as i32) / 2,
            y,
            &countdown,
            self.death_hint,
        );
        y += count_height as i32 + 6;

        let hint = "HOLD TAB FOR SCOREBOARD";
        let (hint_width, _) = self.font.measure_text(hint);
        self.font.draw_text(
            bitmap,
            (width - hint_width as i32) / 2,
            y,
            hint,
            Color::rgba(150, 150, 150, 200),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nonzero(bitmap: &Bitmap) -> usize {
        bitmap.pixels().iter().filter(|pixel| **pixel != 0).count()
    }

    #[test]
    fn hurt_rises_with_damage_and_decays_to_zero() {
        let mut feedback = DamageFeedback::new();
        assert_eq!(feedback.hurt(), 0.0);
        feedback.trigger_hurt(50.0);
        assert!((feedback.hurt() - 0.5).abs() < 1e-6);
        feedback.trigger_hurt(100.0);
        assert_eq!(feedback.hurt(), 1.0);
        feedback.trigger_hurt(-4.0);
        assert_eq!(feedback.hurt(), 1.0);
        feedback.tick(0.25);
        assert!(feedback.hurt() < 1.0);
        let before = feedback.hurt();
        feedback.tick(0.25);
        assert!(feedback.hurt() < before);
        feedback.tick(10.0);
        assert_eq!(feedback.hurt(), 0.0);
        feedback.trigger_hurt(f32::NAN);
        assert_eq!(feedback.hurt(), 0.0);
    }

    #[test]
    fn hit_marker_expires_after_its_duration() {
        let mut feedback = DamageFeedback::new();
        assert!(!feedback.hit_marker_visible());
        feedback.trigger_hit_marker();
        assert!(feedback.hit_marker_visible());
        assert!(feedback.hit_marker_alpha() > 0.9);
        let duration = feedback.hit_marker_duration;
        feedback.tick(duration * 0.5);
        assert!(feedback.hit_marker_visible());
        assert!(feedback.hit_marker_alpha() < 0.75);
        feedback.tick(duration);
        assert!(!feedback.hit_marker_visible());
        assert_eq!(feedback.hit_marker_alpha(), 0.0);
    }

    #[test]
    fn death_screen_draws_title_killer_and_countdown() {
        let mut bitmap = Bitmap::new(320, 200).unwrap();
        let baseline = nonzero(&bitmap);
        assert_eq!(baseline, 0);

        let mut feedback = DamageFeedback::new();
        feedback.set_killer(Some("Alice"));
        assert_eq!(feedback.killer(), Some("Alice"));
        feedback.draw_death_screen(&mut bitmap, 4.0);

        // The veil covers the whole frame and the text adds bright pixels.
        assert!(nonzero(&bitmap) > 0);
        let center = Rect::new(40, 60, 240, 90);
        assert!(nonzero_in(&bitmap, center) > 0);
        // The world behind the veil is dark; a text glyph is much brighter.
        let mut bright = 0;
        for y in center.y..center.bottom() {
            for x in center.x..center.right() {
                let pixel = bitmap.get_pixel(x, y).unwrap().to_le_bytes();
                if pixel[0] > 150 && pixel[1] > 150 && pixel[2] > 150 {
                    bright += 1;
                }
            }
        }
        assert!(bright > 0);
    }

    fn nonzero_in(bitmap: &Bitmap, rect: Rect) -> usize {
        let mut count = 0;
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                if let Ok(pixel) = bitmap.get_pixel(x, y) {
                    if pixel != 0 {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    #[test]
    fn hurt_and_marker_change_pixels() {
        let mut bitmap = Bitmap::new(240, 160).unwrap();
        let mut feedback = DamageFeedback::new();
        feedback.draw(&mut bitmap);
        assert_eq!(nonzero(&bitmap), 0);

        feedback.trigger_hurt(80.0);
        feedback.trigger_hit_marker();
        feedback.draw(&mut bitmap);
        assert!(nonzero(&bitmap) > 0);
        // Centre crosshair marker and the border vignette both drew pixels.
        assert!(nonzero_in(&bitmap, Rect::new(100, 60, 40, 40)) > 0);
        assert!(nonzero_in(&bitmap, Rect::new(0, 0, 240, 8)) > 0);
    }
}
