use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use super::oracle::GlyphBoxTextSystem;
use crate::{
    AnyView, AnyWindowHandle, AppContext as _, Context, Entity, Hsla, IntoElement, NoopTextSystem,
    Render, SpriteAnimationId, StyleRefinement, StyledText, TestAppContext, TextSweep, Window,
    canvas, div, prelude::*, px,
};

const RESTING: Hsla = Hsla {
    h: 0.5,
    s: 0.2,
    l: 0.4,
    a: 0.8,
};
const TEXT: &str = "lighted";
const FRAME: Duration = Duration::from_millis(33);

const SWEEP: TextSweep = TextSweep {
    period: Duration::from_secs(1),
    color: Hsla {
        h: 0.5,
        s: 0.6,
        l: 1.,
        a: 1.,
    },
    left: px(0.),
    // From the first glyph to the last, 9.6 pixels each.
    width: px(57.6),
    reach: px(20.),
    min_frame_interval: FRAME,
};

/// A half faded label that a light crosses once a second.
struct Label {
    sweep: TextSweep,
    renders: Rc<Cell<usize>>,
}

impl Render for Label {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        let sweep = self.sweep;
        div().opacity(0.5).child(
            canvas(
                |bounds, window, cx| {
                    let mut text = div()
                        .text_color(RESTING)
                        .child(StyledText::new(TEXT))
                        .into_any_element();
                    text.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                    text
                },
                move |bounds, mut text, window, cx| {
                    let sweep = TextSweep {
                        left: bounds.left(),
                        ..sweep
                    };
                    window.with_text_sweep(sweep, cx, |window, cx| text.paint(window, cx))
                },
            )
            .size(px(200.)),
        )
    }
}

/// Keeps what the label painted while only this view is drawn.
struct Page {
    label: Entity<Label>,
}

impl Render for Page {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let place = StyleRefinement::default().size(px(200.));
        div().child(AnyView::from(self.label.clone()).cached(place))
    }
}

fn open(
    sweep: TextSweep,
    reduce_motion: bool,
) -> (TestAppContext, AnyWindowHandle, Rc<Cell<usize>>) {
    let mut cx = TestAppContext::with_text_system(Arc::new(GlyphBoxTextSystem(NoopTextSystem)));
    cx.update(|cx| cx.set_reduce_motion(reduce_motion));
    let renders = Rc::new(Cell::new(0));
    let window = cx.add_window(|_, cx| Page {
        label: cx.new(|_| Label {
            sweep,
            renders: renders.clone(),
        }),
    });
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    (cx, window.into(), renders)
}

/// The glyphs' colors `millis` later, in the scene that is there by then.
fn colors_after(cx: &mut TestAppContext, window: AnyWindowHandle, millis: u64) -> Vec<Hsla> {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.update_window(window, |_, window, cx| {
        window.advance_scene_animations(cx);
        let scene = &window.rendered_frame.scene;
        assert_eq!(scene.subpixel_sprites.len(), 0);
        let color = |sprite: &crate::MonochromeSprite| {
            assert!(sprite.animation != SpriteAnimationId::NONE);
            sprite.color
        };
        // A scene keeps its sprites by tile; the text runs from left to right.
        let mut sprites: Vec<_> = scene.monochrome_sprites.iter().collect();
        sprites.sort_by(|a, b| a.bounds.left().0.total_cmp(&b.bounds.left().0));
        sprites.into_iter().map(color).collect()
    })
    .unwrap()
}

#[test]
fn the_light_moves_without_rendering_the_text_again() {
    let (mut cx, window, renders) = open(SWEEP, false);
    let before = renders.get();
    let resting = vec![RESTING.opacity(0.5); TEXT.len()];
    assert_eq!(colors_after(&mut cx, window, 0), resting);
    let lit = colors_after(&mut cx, window, 500);
    let strongest = (0..lit.len()).max_by(|a, b| lit[*a].l.total_cmp(&lit[*b].l));
    assert_eq!(strongest, Some(TEXT.len() / 2), "{lit:?}");
    // No glyph is stronger than the element's own opacity lets it be.
    assert!(lit.iter().all(|color| color.a <= 0.5));
    assert!(lit[strongest.unwrap()].a > resting[0].a);
    assert_eq!(colors_after(&mut cx, window, 500), resting);
    assert_eq!(renders.get(), before);
    let interval = cx
        .update_window(window, |_, window, _| {
            window.rendered_frame.scene.animation_frame_interval()
        })
        .unwrap();
    assert_eq!(interval, Some(FRAME));
}

#[test]
fn a_reused_label_keeps_its_light() {
    let (mut cx, window, renders) = open(SWEEP, false);
    let before = renders.get();
    let lit = colors_after(&mut cx, window, 500);
    assert!(lit.iter().any(|color| color.l > RESTING.l));
    cx.update_window(window, |page, window, cx| {
        cx.notify(page.entity_id());
        window.draw(cx).clear(cx);
    })
    .unwrap();
    assert_eq!(renders.get(), before, "the label was painted again");
    assert_eq!(colors_after(&mut cx, window, 1000), lit);
}

/// The text in its own color, in a window that need not wake for it.
fn assert_unlit(sweep: TextSweep, reduce_motion: bool) {
    let (mut cx, window, _) = open(sweep, reduce_motion);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(window, |_, window, cx| {
        window.advance_scene_animations(cx);
        let scene = &window.rendered_frame.scene;
        assert_eq!(scene.monochrome_sprites.len(), TEXT.len());
        for sprite in &scene.monochrome_sprites {
            assert_eq!(sprite.color, RESTING.opacity(0.5));
        }
        assert_eq!(scene.animation_frame_interval(), None);
    })
    .unwrap();
}

#[test]
fn reduced_motion_leaves_the_text_unlit() {
    assert_unlit(SWEEP, true);
}

#[test]
fn a_sweep_that_cannot_move_leaves_the_text_unlit() {
    let period = Duration::ZERO;
    assert_unlit(TextSweep { period, ..SWEEP }, false);
    for reach in [px(0.), px(-1.)] {
        assert_unlit(TextSweep { reach, ..SWEEP }, false);
    }
}
