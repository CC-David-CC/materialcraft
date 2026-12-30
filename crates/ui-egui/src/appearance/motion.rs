//! Graphite feedback for both Craft controls and the parts painted by MaterialCraft.
//! Only the paint changes over time. Hit testing, focus and edits always use the current frame.

use craft_ui::runtime::{
    env::Env,
    motion::{ControlMotion, Transition, Tween},
};
use egui::{Color32, Context, Id};

pub(crate) static CONTROLS: ControlMotion = ControlMotion::new(Transition::new(120, [34, 0, 28, 100]), Transition::new(320, [42, 0, 58, 100]))
    .with_expand(Transition::new(185, [34, 0, 28, 100]))
    .with_delays(60, 180);

#[derive(Clone, Copy)]
pub(crate) enum Trigger {
    Hover,
    State,
}

pub(crate) fn enabled(env: &Env) -> bool {
    env.motion.controls.is_some() && env.motion.mode == craft_behavior::MotionMode::Full
}

pub(crate) fn blend(from: Color32, to: Color32, t: f32) -> Color32 {
    from.lerp_to_gamma(to, t)
}

#[derive(Clone)]
struct PaintFade {
    tween: Tween<f32>,
    source: Trigger,
    seen: u64,
}

#[derive(Clone, Default)]
struct Fades {
    live: std::collections::HashMap<Id, PaintFade>,
    swept: u64,
}

pub(crate) fn fade(ctx: &Context, env: &Env, id: Id, target: bool, trigger: Trigger) -> f32 {
    feedback(ctx, env, id, target, trigger).0
}

/// Keep the previous source while fading out, so deselection never flashes the hover color.
/// A card's appearance belongs to its viewport. Idle rows don't allocate any animation state.
pub(crate) fn feedback(ctx: &Context, env: &Env, id: Id, target: bool, trigger: Trigger) -> (f32, Trigger) {
    if !enabled(env) || craft_ui::runtime::measure::active(ctx) {
        return (f32::from(u8::from(target)), trigger);
    }
    let viewport = ctx.viewport_id().0;
    let frame = ctx.cumulative_frame_nr();
    let prior = ctx.data_mut(|data| {
        let store = data.get_temp_mut_or_default::<Fades>(viewport);
        // A node or dock can disappear while active. Retire abandoned feedback periodically.
        if frame.saturating_sub(store.swept) >= 120 {
            store.live.retain(|_, entry| frame.saturating_sub(entry.seen) <= 120);
            store.swept = frame;
        }
        store.live.get_mut(&id).map(|entry| {
            entry.seen = frame;
            if target {
                entry.source = trigger;
            }
            entry.clone()
        })
    });
    if prior.is_none() && !target {
        return (0.0, trigger);
    }
    let mut entry = prior.unwrap_or_else(|| PaintFade { tween: Tween::at(0.0), source: trigger, seen: frame });
    if target && entry.tween.is_settled() && entry.tween.shown() == 1.0 {
        return (1.0, trigger);
    }
    let delay = if matches!(trigger, Trigger::Hover) { CONTROLS.hover_delay } else { 0 };
    let value = CONTROLS.feedback(ctx, &mut entry.tween, target, delay);
    let source = entry.source;
    ctx.data_mut(|data| {
        let store = data.get_temp_mut_or_default::<Fades>(viewport);
        if !target && entry.tween.is_settled() {
            store.live.remove(&id);
        } else {
            store.live.insert(id, entry);
        }
    });
    (value, source)
}
