//! A band of light that crosses a line of text again and again, moved in the
//! scene that is already there like [`crate::Svg::with_timed_transformation`].

use crate::{App, Hsla, MonochromeSprite, Pixels, SpriteAnimation, Window};
use std::time::Duration;

/// A band of light that crosses painted text from left to right once per
/// period, for [`Window::with_text_sweep`]. Every sweep follows the app's
/// shared animation clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSweep {
    /// How long one pass takes.
    pub period: Duration,
    /// The color of a glyph in the middle of the band. Away from the band a
    /// glyph has the color it is painted with.
    pub color: Hsla,
    /// The left edge of the text, in the window.
    pub left: Pixels,
    /// How wide the text is. The band starts and ends just outside of it.
    pub width: Pixels,
    /// How far the light reaches to each side of its middle.
    pub reach: Pixels,
    /// How often the window is presented while only the light moves.
    pub min_frame_interval: Duration,
}

impl TextSweep {
    /// How lit a glyph that starts at `x` is, 0 to 1, `elapsed` time after the
    /// animation clock started.
    fn light_at(&self, x: Pixels, elapsed: Duration) -> f32 {
        if self.period.is_zero() || self.reach.0 <= 0. {
            return 0.;
        }
        let into_pass = Duration::from_nanos((elapsed.as_nanos() % self.period.as_nanos()) as u64);
        let progress = into_pass.as_secs_f32() / self.period.as_secs_f32();
        let middle = progress * (self.width + self.reach * 2.).0 - self.reach.0;
        (1. - ((x - self.left).0 - middle).abs() / self.reach.0).clamp(0., 1.)
    }

    /// The color at `x` of a glyph painted in `resting`, both colors as faded
    /// as `opacity` makes the element.
    pub(crate) fn color_at(
        &self,
        x: Pixels,
        resting: Hsla,
        opacity: f32,
        elapsed: Duration,
    ) -> Hsla {
        let light = self.light_at(x, elapsed);
        let lit = self.color.opacity(opacity);
        let between = |from: f32, to: f32| from + (to - from) * light;
        Hsla {
            h: if light > 0. { lit.h } else { resting.h },
            s: between(resting.s, lit.s),
            l: between(resting.l, lit.l),
            a: between(resting.a, lit.a),
        }
    }
}

/// The sweep of the text being painted.
#[derive(Clone, Copy)]
pub(crate) struct PaintedSweep {
    sweep: TextSweep,
    /// Set where sprites cannot move: the time to paint the text at.
    still_at: Option<Duration>,
}

impl Window {
    /// Paints with `paint`, whose text a band of light crosses. The text is
    /// painted once: on later frames the window moves the light in the scene it
    /// already has. Emoji and decorations keep their colors. With
    /// [`App::reduce_motion`] the text is painted without the light.
    ///
    /// The text is drawn without subpixel antialiasing.
    pub fn with_text_sweep<R>(
        &mut self,
        sweep: TextSweep,
        cx: &mut App,
        paint: impl FnOnce(&mut Self, &mut App) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint();
        if cx.reduce_motion() {
            return paint(self, cx);
        }
        // A scroll layer keeps its content as pictures, in which a sprite
        // cannot change. Asking for a frame from inside it makes the container
        // draw without its layer, and the light moves there.
        let still_at = crate::fast::layers::paint::inside_layer(self).then(|| {
            self.request_animation_frame();
            self.animation_elapsed(cx)
        });
        let around = self
            .fast_text_sweep
            .replace(PaintedSweep { sweep, still_at });
        let result = paint(self, cx);
        self.fast_text_sweep = around;
        result
    }

    /// Adds the sprite of a glyph that starts at `x` to the scene, lit by the
    /// sweep it is painted in.
    pub(crate) fn insert_glyph_sprite(&mut self, mut sprite: MonochromeSprite, x: Pixels) {
        let Some(PaintedSweep { sweep, still_at }) = self.fast_text_sweep else {
            self.next_frame.scene.insert_primitive(sprite);
            return;
        };
        let opacity = self.element_opacity;
        match still_at {
            Some(elapsed) => {
                sprite.color = sweep.color_at(x, sprite.color, opacity, elapsed);
                self.next_frame.scene.insert_primitive(sprite);
            }
            None => self
                .next_frame
                .scene
                .insert_animated_sprite(sprite, SpriteAnimation::light(sweep, x, opacity)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hsla, px};

    const RESTING: Hsla = Hsla {
        h: 0.5,
        s: 0.2,
        l: 0.4,
        a: 0.8,
    };

    fn sweep() -> TextSweep {
        TextSweep {
            period: Duration::from_secs(1),
            color: hsla(0.5, 0.6, 1., 1.),
            left: px(10.),
            width: px(80.),
            reach: px(20.),
            min_frame_interval: Duration::from_millis(33),
        }
    }

    #[test]
    fn the_light_crosses_the_text_from_outside_to_outside() {
        let light = |x, millis| sweep().light_at(px(x), Duration::from_millis(millis));
        for x in [10., 50., 90.] {
            assert_eq!(light(x, 0), 0.);
            assert!(light(x, 999) < 0.05);
        }
        // Halfway the middle of the band is in the middle of the text.
        assert!((light(50., 500) - 1.).abs() < 1e-5);
        assert!((light(60., 500) - 0.5).abs() < 1e-5);
        assert!((light(40., 500) - 0.5).abs() < 1e-5);
        assert_eq!(light(75., 500), 0.);
        assert_eq!(light(50., 500), light(50., 7500));
    }

    #[test]
    fn a_sweep_that_cannot_move_lights_nothing() {
        let still = TextSweep {
            period: Duration::ZERO,
            ..sweep()
        };
        let narrow = TextSweep {
            reach: px(0.),
            ..sweep()
        };
        for sweep in [still, narrow] {
            assert_eq!(
                sweep.color_at(px(50.), RESTING, 1., Duration::from_millis(500)),
                RESTING
            );
        }
    }
}
