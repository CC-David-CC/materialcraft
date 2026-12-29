//! Dialog spacing follows New Graph. The shell supplies the outer margin, the
//! body adds a regular inset and section gaps. Related fields use the item gap.

pub(crate) mod actions;
mod alert;
pub(crate) use alert::alert;
mod forms;
mod panes;

use craft_ui::contract::{Gap, InspectorLabelColumn, LabelScheme, Pad, PadEdges, Show as _, ShowContainer as _};
use craft_ui::form::FieldGroup;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Env, Label, with_values};

use super::{is_graphite, panel_divider};
pub(crate) use forms::show_form;
pub(crate) use panes::{pane, rail, room};

/// The shared prompt bodies start immediately after the title. Ruled leaves the
/// same section gap as our padded forms. Restore the title fill in prompt_band.
pub(crate) fn prompt_style(values: &mut craft_ui::runtime::env::AppValues) {
    values.set(craft_ui::dialog::DialogHeaderLook::Ruled);
}

/// A floating tool panel uses the same inset as New Graph's gallery header.
pub(crate) fn popover<'a>(ui: &egui::Ui, popup: craft_ui::popover::Popover<'a>) -> craft_ui::popover::Popover<'a> {
    if is_graphite(&Env::of(ui)) { popup.pad(Pad::Dialog) } else { popup }
}

/// A popover already supplies its own outer margin.
pub(crate) fn fields() -> Stack<'static> {
    Stack::new().gap(Gap::Item)
}

/// Labeled fields use the same spacing as a stack of related controls.
pub(crate) fn field_group(ui: &egui::Ui, label: impl Into<Label>) -> FieldGroup {
    if is_graphite(&Env::of(ui)) { inspector_group(label) } else { FieldGroup::new(label) }
}

pub(crate) fn inspector_group(label: impl Into<Label>) -> FieldGroup {
    FieldGroup::new(label).labels(LabelScheme::Inspector).gap(Gap::Item)
}

pub(crate) fn sections() -> Stack<'static> {
    Stack::new().fill_width().gap(Gap::Section)
}

pub(crate) fn body() -> Stack<'static> {
    sections().pad(Pad::Regular)
}

/// The surrounding pane or tab strip already supplies the vertical margins.
pub(crate) fn inset_sides() -> Stack<'static> {
    body().pad_edges(PadEdges::Inline)
}

/// In a tabbed body the side margins already belong to the parent.
pub(crate) fn inset_ends() -> Stack<'static> {
    body().pad_edges(PadEdges::Block)
}

pub(crate) fn columns_width(env: &Env) -> f32 {
    env.tokens.size.dialog.columns - 2.0 * env.tokens.space.pad.dialog
}

/// Export and About share the same tab inset and field columns.
pub(crate) fn tabbed<T: Default>(ui: &mut egui::Ui, mut content: impl FnMut(&mut egui::Ui) -> T) -> T {
    const LABEL_SHARE: f32 = 0.22;
    let env = Env::of(ui);
    if !is_graphite(&env) {
        return content(ui);
    }

    let labels = InspectorLabelColumn::at_least((columns_width(&env) - 2.0 * env.tokens.space.pad.regular) * LABEL_SHARE);
    let form = with_values(
        ui,
        |values| {
            values.set(labels);
        },
        |ui| inset_sides().labels(LabelScheme::Inspector).show(ui, |ui, _| content(ui)),
    );
    form.inner.unwrap_or_default()
}

/// A short form needs only the body padding above its actions. A scrollable
/// form can use the returned bounds to separate its pinned footer.
pub(crate) fn form(ui: &mut egui::Ui, mut content: impl FnMut(&mut egui::Ui)) -> egui::Rect {
    if !is_graphite(&Env::of(ui)) {
        content(ui);
        return ui.min_rect();
    }

    body().labels(LabelScheme::Inspector).show(ui, |ui, _| content(ui)).output.rect
}

/// In a column of distinct sections give the divider a full gap on both sides.
pub(crate) fn separator(ui: &mut egui::Ui) {
    let env = Env::of(ui);
    let line = craft_ui::display::Divider::horizontal().show(ui).rect;
    if is_graphite(&env) && line.is_positive() && ui.is_rect_visible(line) {
        ui.painter().rect_filled(line, 0, panel_divider(&env));
    }
}

/// A section rule divides the gap evenly, without taking space from the next group.
pub(crate) fn section_rule(ui: &egui::Ui, row: egui::Rect) {
    panel_rule(ui, row, Env::of(ui).tokens.space.gap.section);
}

/// A full-width separator inside the dialog's frame, independent of the form's inset.
pub(crate) fn rule(ui: &egui::Ui, body: egui::Rect, y: f32) {
    let env = Env::of(ui);
    if !is_graphite(&env) || !body.is_positive() || !body.is_finite() || ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
        return;
    }

    let edge = env.tokens.stroke.thin;
    let bleed = panes::bleed(&env);
    let line = egui::Rect::from_center_size(egui::pos2(body.center().x, y), egui::vec2(body.width() + 2.0 * bleed, edge));
    let clip = ui.clip_rect().expand2(egui::vec2(bleed, edge));
    ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip).rect_filled(line, 0, panel_divider(&env));
}

/// The footer stays outside the scrollable body even when the last row is below the fold.
pub(crate) fn footer_rule(ui: &egui::Ui, body: egui::Rect) {
    let bottom = body.bottom().min(ui.clip_rect().bottom()).min(ui.max_rect().bottom());
    rule(ui, body, bottom);
}

/// Divide panes right up to the title and footer. In a narrow dialog the
/// panes stack, so their divider instead meets the two sides of the frame.
pub(crate) fn split(ui: &egui::Ui, body: egui::Rect, a: egui::Rect, b: egui::Rect) {
    let env = Env::of(ui);
    if !is_graphite(&env) || !body.is_positive() || !body.is_finite() || !a.is_positive() || !b.is_positive() || a.intersects(b) {
        return;
    }

    if a.bottom() <= b.top() || b.bottom() <= a.top() {
        return rule(ui, body, (a.bottom().min(b.bottom()) + a.top().max(b.top())) * 0.5);
    }

    let x = (a.right().min(b.right()) + a.left().max(b.left())) * 0.5;
    let edge = env.tokens.stroke.thin;
    let inset = panes::title_inset(&env);
    let line = egui::Rect::from_x_y_ranges(x - edge * 0.5..=x + edge * 0.5, body.top() - inset..=body.bottom());
    let clip = ui.clip_rect().expand2(egui::vec2(0.0, inset));
    ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip).rect_filled(line, 0, panel_divider(&env));
}

/// Separate a toolbar from its panel in the existing gap, keeping the controls' hit targets intact.
pub(crate) fn panel_rule(ui: &egui::Ui, row: egui::Rect, gap: f32) {
    let env = Env::of(ui);
    let edge = env.tokens.stroke.thin;
    if row.is_positive() && gap >= edge && is_graphite(&env) {
        let top = row.bottom() + (gap - edge) * 0.5;
        let rule = egui::Rect::from_x_y_ranges(row.x_range(), top..=top + edge);
        ui.painter().rect_filled(rule, 0, panel_divider(&env));
    }
}

/// Keep the shared dialogs' own layout, buttons, shortcuts and alert semantics.
/// The kit couples its band to a tight row gap, so fill the top of the standard
/// ruled frame behind its title, before the title and close control are painted.
pub(crate) fn prompt_band(ui: &egui::Ui, layer: egui::LayerId) {
    use craft_ui::style::{StyleCx, SurfaceKind, UiTokens, rgba_color};
    use egui::Shape;

    let env = Env::of(ui);
    if !is_graphite(&env) || ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
        return;
    }

    let style = StyleCx::of_env(ui.ctx(), &env);
    let surface = style.surface(SurfaceKind::Dialog);
    let tokens = &env.tokens;
    let edge = tokens.stroke.thin;
    let height = style.control().height + 2.0 * tokens.space.pad.dialog;
    let fill = rgba_color(tokens.color.surface.chrome);
    let corners = egui::CornerRadius { sw: 0, se: 0, ..UiTokens::corner(tokens.shape.radius.surface - edge) };
    ui.ctx().graphics_mut(|layers| {
        let Some(list) = layers.get_mut(layer) else { return };
        if list.next_idx().0 == 0 {
            return;
        }

        list.mutate_shape(egui::layers::ShapeIdx(0), |frame| {
            let Shape::Vec(parts) = &mut frame.shape else { return };
            let Some(panel) = parts.iter().find_map(|part| match part {
                Shape::Rect(rect) if rect.fill == surface.fill && rect.corner_radius == surface.radius => Some(rect.rect),
                _ => None,
            }) else {
                return;
            };

            if panel.height() > height {
                let bar = panel.shrink(edge).with_max_y(panel.top() + height);
                parts.push(Shape::rect_filled(bar, corners, fill));
            }
        });
    });
}
