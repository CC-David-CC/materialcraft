//! Compatibility for the pinned updater, which builds its own button row. Keep
//! the real dialog host, including queued offers, focus and update decisions.
//! Once we pin storytold/craft-libs#12849 this becomes one scope value.

use craft_theme::{AppSizes, Appearance, Contrast, Mode, Size, SizeValue::Number};
use craft_ui::contract::{ShowContainer as _, ThemeScope};
use craft_ui::dialog::{DialogHeaderLook, DialogHost, dialog_id};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Env, with_values};
use craft_ui::shell::WindowDialogs;
use std::sync::{Arc, OnceLock};

use crate::appearance::graphite;

pub(crate) fn active(app: &crate::MaterialCraftApp) -> bool {
    app.updates_rt.updater.as_ref().is_some_and(|updater| updater.prompt_open() || !matches!(updater.status(), super::Status::Idle))
}

pub(crate) fn prepare(root: &mut craft_ui::runtime::env::RootEnv, app: &crate::MaterialCraftApp) {
    if active(app) && Arc::ptr_eq(&root.sizes, graphite::sizes()) {
        root.sizes = sizes(root.density);
    }
}

/// The kit can scope a density but cannot scope individual sizes. For the
/// updater only, resolve the other slot from the user's active preset, then
/// use the padded content margin and the same compact title treatment.
fn sizes(active: Size) -> Arc<AppSizes> {
    static COMPACT: OnceLock<Arc<AppSizes>> = OnceLock::new();
    static COMFORTABLE: OnceLock<Arc<AppSizes>> = OnceLock::new();
    let cache = match active {
        Size::Compact => &COMPACT,
        Size::Comfortable => &COMFORTABLE,
    };
    cache
        .get_or_init(|| {
            let mut sizes = AppSizes::clone(graphite::sizes());
            let theme = graphite::root(Default::default(), Default::default());
            let appearance = Appearance { size: active, mode: Mode::Dark, contrast: Contrast::Standard, text_size: Default::default(), reduced_motion: false };
            let metrics = craft_theme::explain_sized(theme, appearance, None, &sizes);
            let tokens = metrics.resolved.tokens;
            let scoped = match active {
                Size::Compact => &mut sizes.comfortable,
                Size::Comfortable => &mut sizes.compact,
            };
            *scoped = metrics.sizes.into_iter().map(|s| (s.path, s.value)).collect();
            scoped.extend([
                // The flat header keeps its own height and indents the title by
                // the dialog pad minus a tight gap. Its close glyph is a stroked X.
                ("space.gap.tight".into(), Number(tokens.space.pad.regular)),
                ("size.icon.glyph_sm".into(), Number(tokens.space.pad.regular)),
                ("stroke.medium".into(), Number(tokens.stroke.thin)),
                ("space.gap.row".into(), Number(tokens.space.gap.section)),
                ("space.pad.dialog".into(), Number(tokens.space.pad.dialog + tokens.space.pad.regular)),
                ("size.bar.dialog_title".into(), Number(tokens.size.control.md + 2.0 * tokens.space.pad.dialog)),
            ]);
            Arc::new(sizes)
        })
        .clone()
}

/// The shell normally runs the host immediately after the dock body. Defer
/// that one run so only the update prompts inherit their own layout.
pub(crate) fn defer(ui: &egui::Ui, dialogs: &WindowDialogs) -> Option<DialogHost> {
    if ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) || !graphite::is_graphite(&Env::of(ui)) {
        return None;
    }
    dialogs.with(|host| {
        let updates_only = host.stack().ids().all(|id| id == dialog_id("updateDialog.check") || id == dialog_id("updateDialog.prompt"));
        (updates_only && !host.is_empty()).then(|| std::mem::take(host))
    })
}

pub(crate) fn show(ui: &mut egui::Ui, dialogs: &WindowDialogs, shell: impl FnOnce(&mut egui::Ui) -> Option<DialogHost>) {
    craft_ui::runtime::env::with_env(
        ui,
        |scope| {
            scope.words = super::dialog_titles();
            crate::appearance::dialog::prompt_style(&mut scope.values);
            scope.values.set(craft_update::stack_dialogs::UpdateHeadLook::Thumbnail);
        },
        |ui| {
            if let Some(host) = shell(ui) {
                dialogs.with(|current| *current = host);
                finish(ui, dialogs);
            }
        },
    );
}

fn finish(ui: &mut egui::Ui, dialogs: &WindowDialogs) {
    let active = craft_ui::style::StyleCx::of_env(ui.ctx(), &Env::of(ui)).density();
    let density = match active {
        Size::Compact => Size::Comfortable,
        Size::Comfortable => Size::Compact,
    };
    Stack::new().theme(ThemeScope::new().density(density)).show_at(ui, ui.max_rect(), |ui, _| {
        if !ui.is_sizing_pass() && !craft_ui::runtime::measure::active(ui.ctx()) {
            with_values(
                ui,
                |values| {
                    values.set(DialogHeaderLook::Flat);
                },
                |ui| dialogs.with(|host| host.run(ui)),
            );
        }
    });
}
