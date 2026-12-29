//! Fast, interruptible feedback. Animate only the ink inside a control so that
//! layout, keyboard focus, and hit targets don't have to follow the animation.
use super::*;

const SNAP: SpringConfig = SpringConfig::new(2500., 100., 1.);
const POP: SpringConfig = SpringConfig::new(2304., 76., 1.);
const EPSILON: f32 = 0.006;
pub(super) const TAB_WIDTH: f32 = 54.;

fn duration(cx: &App) -> Duration {
    if cx.reduce_motion() {
        Duration::ZERO
    } else {
        cx.theme()
            .motion
            .duration_fast
            .min(Duration::from_millis(160))
    }
}

// The stagger and pause fit in a single cycle so its seam is still.
fn beat(phase: f32, index: usize) -> f32 {
    let t = ((phase - 0.13 * index as f32) / 0.50).clamp(0., 1.);
    (std::f32::consts::PI * t).sin().powi(2)
}

pub(super) fn working(active: bool, cx: &App) -> AnyElement {
    let ink = cx.theme().primary;
    let dots = div()
        .flex_none()
        .w(px(16.))
        .h(px(12.))
        .flex()
        .items_center()
        .gap(px(2.));
    let frame = move |row: Div, phase| {
        row.children((0..3).map(|i| {
            let amplitude = beat(phase, i);
            div()
                .relative()
                .size(px(4.))
                .rounded_full()
                .top(px(-2.5 * amplitude))
                .bg(ink.opacity(0.60 + 0.40 * amplitude))
        }))
    };
    if !active || duration(cx).is_zero() {
        return frame(dots, 0.).into_any_element();
    }
    // Share one capped animation between the dots, only on the active run.
    dots.with_animation(
        "ordinary.chat.working",
        Animation::new(Duration::from_millis(1200))
            .repeat()
            .with_max_fps(24.),
        frame,
    )
    .into_any_element()
}

pub(super) fn chat_marker(selected: bool, elapsed: Option<Duration>, cx: &App) -> Div {
    let marker = div().w(px(4.)).flex_none().rounded_full();
    if !selected {
        return marker.h(px(4.));
    }
    // Use the selection's age, not the row's mount time. Virtualization and
    // busy-state changes can recreate a perfectly stationary sidebar row.
    let progress = elapsed.map_or(1., |age| {
        let start = SpringState {
            position: 0.,
            velocity: 0.,
        };
        POP.step(start, 1., age.as_secs_f32()).position
    });
    marker
        .bg(cx.theme().primary)
        .h(px(4. + 11. * progress))
        .opacity(0.55 + 0.45 * progress.min(1.))
}

pub(super) fn review_tab(index: usize, cx: &App) -> AnyElement {
    let tab = div()
        .absolute()
        .top_0()
        .h_full()
        .w(px(TAB_WIDTH))
        .rounded_lg()
        .bg(cx.theme().border);
    let target = index as f32;
    if duration(cx).is_zero() {
        return tab.left(px(TAB_WIDTH * target)).into_any_element();
    }
    tab.with_spring(
        "review.view",
        SpringAnimation::new(SNAP).to(target).with_epsilon(EPSILON),
        |pill, t| pill.left(px(TAB_WIDTH * t.clamp(0., 2.))),
    )
    .into_any_element()
}

pub(super) fn review_fill(fraction: f32, cx: &App) -> AnyElement {
    let fill = div().h_full().rounded_full().bg(cx.theme().primary);
    if duration(cx).is_zero() {
        return fill.w(relative(fraction)).into_any_element();
    }
    fill.with_spring(
        "summary.progress",
        SpringAnimation::new(SNAP)
            .to(fraction)
            .from(0.)
            .with_epsilon(0.001),
        |bar, t| bar.w(relative(t.clamp(0., 1.))),
    )
    .into_any_element()
}

/// Flash once on a successful action. Leave the final confirmation legible
/// even with all motion turned off.
pub(super) fn confirm(button: Button, flash: bool, cx: &App) -> AnyElement {
    let time = duration(cx);
    if !flash || time.is_zero() {
        return button.into_any_element();
    }
    let ink = cx.theme().primary;
    button
        .with_animation("action.confirm", Animation::new(time), move |button, t| {
            button.bg(ink.opacity(0.12 + 0.20 * (1. - t).powi(2)))
        })
        .into_any_element()
}

pub(super) fn settings(panel: Div, cx: &App) -> AnyElement {
    let time = duration(cx);
    if time.is_zero() {
        return panel.into_any_element();
    }
    let ease = cx.theme().motion.easing_enter.clone();
    panel
        .relative()
        .with_animation(
            "settings.enter",
            Animation::new(time).with_easing(move |t| ease.sample(t).clamp(0., 1.)),
            |el, t| el.top(px(6. * (1. - t))).opacity(0.85 + 0.15 * t),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn interaction_motion_activity_is_staggered_and_rests_at_the_seam() {
        for i in 0..3 {
            assert_eq!(beat(0., i), 0.);
            assert!(beat(0.25 + 0.13 * i as f32, i) > 0.999);
            assert!(beat(0.8, i) < 0.001);
            assert!(beat(1., i) < 0.001);
        }
        assert!(beat(0.25, 0) > beat(0.25, 1) && beat(0.25, 1) > beat(0.25, 2));
    }

    #[::core::prelude::v1::test]
    fn interaction_motion_settles_quickly_without_overshooting_tabs() {
        for hz in [30, 60, 120, 144] {
            let mut tab = SpringState {
                position: 0.,
                velocity: 0.,
            };
            let mut marker = tab;
            for _ in 0..(hz + 4) / 5 {
                tab = SNAP.step(tab, 2., 1. / hz as f32);
                marker = POP.step(marker, 1., 1. / hz as f32);
                assert!((0.0..=2.0).contains(&tab.position));
                assert!((0.0..=1.04).contains(&marker.position));
            }
            assert!(SNAP.is_settled(tab, 2., EPSILON));
            assert!(POP.is_settled(marker, 1., EPSILON));
        }
    }

    #[::core::prelude::v1::test]
    fn interaction_motion_retargets_a_switched_tab_without_replaying() {
        let start = SpringState {
            position: 0.,
            velocity: 0.,
        };
        let midway = SNAP.step(start, 2., 0.030);
        assert!(midway.position > 0. && midway.position < 2.);
        let end = SNAP.step(midway, 0., 0.2);
        assert!(SNAP.is_settled(end, 0., EPSILON));
    }
}
