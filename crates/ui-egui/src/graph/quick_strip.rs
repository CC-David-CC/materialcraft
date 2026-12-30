//! Draggable quick nodes and alignment tools. Material graphs also have a parent size group.
//! A narrow row folds the alignment tools first, then the parent size, then the last tiles.

use super::toolbar::{ATOMIC_QUICK, DOT, alignment_panel, alignment_tools, import_menu, parent_size, stack_checkbox};
use super::{NodeBadge, NodePalette, NodeType};
use super::{quick_group::QuickGroup, quick_group_target::QuickGroupTarget};
use super::{quick_node_tile::QuickNodeTile, quick_strip_plan::QuickStripPlan};
use crate::toolbar::option_button;
use crate::{MaterialCraftApp, appearance::dialog, i18n::tr};
use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_theme::{ControlSize, CustomVariant, Variant};
use craft_ui::{
    bars::Bar,
    buttons::icon_button::IconButtonStyleKey,
    contract::{Bind, Gap, PopupKind, Props as _, Show as _, ShowContainer as _},
    display::Elide,
    layout_components::Row,
    menu::MenuItem,
    popover::Popover,
    primitives::{Glyph, IconSpec, paint_icon},
    runtime::{commands::CommandRef, env::Env},
    style::{DataColor, StyleCx, UiTokens, rgba_color},
};
use egui::{Color32, Painter, Rect, Shape, Ui, Vec2, vec2};
use serde_json::json;
use std::sync::LazyLock;

// Creation tools keep their resting face under the pointer. Craft still paints keyboard focus.
const NODE_TILE: CustomVariant = CustomVariant::new::<IconButtonStyleKey>("materialcraft.graph-node-tile", |tokens| {
    let mut look = Variant::GHOST.resolve(tokens);
    look.edge = None;
    look.fill.hover = look.fill.rest;
    look.text.hover = look.text.rest;
    look.fill.pressed = look.fill.hover;
    look.text.pressed = look.text.hover;
    look
});

fn layout_for(app: &mut MaterialCraftApp) -> &mut super::QuickLayout {
    if app.function_editor.is_some() { &mut app.ui.function_toolbars } else { &mut app.ui.graph_toolbars }
}

/// The material shortcuts have fixed command parameters. Annotation commands after
/// them depend on the current camera and selection and must stay live.
static ATOMIC_TILES: LazyLock<Vec<QuickNodeTile>> = LazyLock::new(|| {
    ATOMIC_QUICK
        .iter()
        .flat_map(|group| group.iter())
        .map(|(def, icon)| QuickNodeTile {
            icon,
            command: CommandRef::with_params("ui.graph.quickAdd", json!({"def": def})),
            label: None,
            node: Some(NodeType::Material(def)),
        })
        .collect()
});

fn extra_tiles(function: bool, annotations: Vec<(&'static str, CommandRef, &'static str)>) -> Vec<QuickNodeTile> {
    let plain = annotations.into_iter().map(|(icon, command, label)| QuickNodeTile { icon, command, label: Some(label), node: None });
    // Function and processor graphs use a passthrough for the routing Dot.
    let (def, icon, label, node) = if function {
        let op = "passthrough";
        (op, crate::function::library::operation_icon(op), "Dot", NodeType::Function(op))
    } else {
        (DOT.0, DOT.1, "Dot Node", NodeType::Material(DOT.0))
    };
    let dot = QuickNodeTile { icon, command: CommandRef::with_params("ui.graph.quickAdd", json!({"def": def})), label: Some(label), node: Some(node) };
    plain.chain([dot]).collect()
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, annotations: Vec<(&'static str, CommandRef, &'static str)>) {
    let env = Env::of(ui);
    let grip = StyleCx::of_env(ui.ctx(), &env).control_of(ControlSize::Sm).icon;
    let function = app.function_editor.is_some();
    let prefs = &app.ui.prefs;
    let (nodes, parent, align) = (prefs.show_node_toolbar, !function && prefs.show_parent_toolbar, prefs.show_align_tools);
    let extra = if nodes { extra_tiles(function, annotations) } else { Vec::new() };
    let atomic = if nodes && !function { ATOMIC_TILES.as_slice() } else { &[] };
    let tiles: Vec<_> = atomic.iter().chain(&extra).collect();

    let pitch = env.tokens.size.control.sm + env.tokens.space.gap.tight;
    let widths = app.graph.strip;
    let layout = *layout_for(app);
    let room = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if !room.is_positive() {
        return;
    }

    let visible = |group| match group {
        QuickGroup::Nodes => nodes,
        QuickGroup::Parent => parent,
        QuickGroup::Align => align,
    };
    let docked = |group| visible(group) && layout.floating(group).is_none();
    let pad = 2.0 * env.tokens.space.pad.control;
    let plan = QuickStripPlan::fit(
        room.width() - pad,
        if docked(QuickGroup::Nodes) { tiles.len() } else { 0 },
        pitch,
        grip,
        docked(QuickGroup::Parent).then_some(widths.parent),
        docked(QuickGroup::Align).then_some(widths.align),
    );
    let mut moving = None;
    let mut docked_rects = Vec::new();
    let row = bar("Quick nodes")
        .show(ui, |ui, _| {
            docked_rects.clear();
            for group in layout.order.into_iter().filter(|&group| docked(group)) {
                let (rect, active) = group_row(app, ui, group, &tiles, plan);
                docked_rects.push((group, rect));
                if active {
                    moving = Some(group);
                }
            }
        })
        .output
        .response
        .rect;

    let size = |group| {
        vec2(
            pad + match group {
                QuickGroup::Nodes => grip + pitch * tiles.len() as f32,
                QuickGroup::Parent => widths.parent.0,
                QuickGroup::Align => widths.align.0,
            },
            row.height(),
        )
    };
    for group in layout.order.into_iter().filter(|&group| visible(group)) {
        let Some(at) = layout.floating(group) else { continue };
        let rect = crate::viewport_toolbar::floating_rect(room, at, size(group));
        let plan = QuickStripPlan::fit(
            rect.width() - pad,
            if group == QuickGroup::Nodes { tiles.len() } else { 0 },
            pitch,
            grip,
            (group == QuickGroup::Parent).then_some(widths.parent),
            (group == QuickGroup::Align).then_some(widths.align),
        );
        crate::viewport_toolbar::floating(ui, (function, group), room, rect, |ui| {
            let _ = bar(group.label()).show(ui, |ui, _| {
                if group_row(app, ui, group, &tiles, plan).1 {
                    moving = Some(group);
                }
            });
        });
    }
    if let Some(group) = moving {
        let target = QuickGroupTarget { group, room, row, docked: &docked_rects, size: size(group) };
        if let Some((landing, _)) = crate::viewport_toolbar::drop_in(ui, room, &target) {
            layout_for(app).land(group, landing);
            ui.ctx().request_repaint();
        }
    }
}

fn bar(label: &'static str) -> Bar<'static> {
    crate::toolbar::tools(label).gap(Gap::None)
}

fn group_row(app: &mut MaterialCraftApp, ui: &mut Ui, group: QuickGroup, tiles: &[&QuickNodeTile], plan: QuickStripPlan) -> (egui::Rect, bool) {
    let gap = if group == QuickGroup::Nodes { Gap::None } else { Gap::Tight };
    let mut moving = false;
    // A folded row's measured width cannot constrain the controls when the group expands.
    let expanded = match group {
        QuickGroup::Nodes => plan.tiles == tiles.len(),
        QuickGroup::Parent => plan.parent_whole,
        QuickGroup::Align => plan.align_whole,
    };
    let row = Row::new()
        .id_salt((app.function_editor.is_some(), group, expanded))
        .gap(gap)
        .show(ui, |ui, _| {
            moving = crate::viewport_toolbar::grip(ui, group.label(), false, |ui| layout_for(app).positions(ui, group));
            match group {
                QuickGroup::Nodes => {
                    let (shown, folded) = tiles.split_at(plan.tiles);
                    let count = if app.function_editor.is_some() { 0 } else { shown.len().min(ATOMIC_TILES.len()) };
                    if count != 0 {
                        // Craft tracks the buttons' command states, style, focus and input.
                        // Only the number of visible shortcuts changes when this group folds.
                        craft_ui::contract::MemoView::new("atomic-shortcuts", count, |count, ui| {
                            let gap = Env::of(ui).tokens.space.gap.tight;
                            for (index, tile) in ATOMIC_TILES[..*count].iter().enumerate() {
                                if index > 0 {
                                    ui.add_space(gap);
                                }
                                show_tile(ui, tile);
                            }
                        })
                        .shown_out_of_view()
                        .show(ui);
                    }
                    for (index, tile) in shown.iter().enumerate().skip(count) {
                        if index > 0 {
                            ui.add_space(Env::of(ui).tokens.space.gap.tight);
                        }
                        show_tile(ui, tile);
                    }
                    if !folded.is_empty() {
                        ui.add_space(Env::of(ui).tokens.space.gap.tight);
                        more_tiles(ui, folded.iter().copied());
                    }
                }
                QuickGroup::Parent => {
                    if plan.parent_whole {
                        parent_size(app, ui)
                    } else {
                        folded_parent_size(app, ui)
                    }
                }
                QuickGroup::Align => {
                    stack_checkbox(app, ui);
                    if plan.align_whole { alignment_tools(ui) } else { folded_alignment_tools(app, ui) }
                }
            }
        })
        .output;
    // An invisible measurement pass can return an empty row. Keep the last useful
    // width so the next pass still reserves space for the group's overflow button.
    let width = row.rect.width();
    if width <= 0.0 {
        return (row.rect, moving);
    }

    match group {
        QuickGroup::Nodes => import_menu(app, ui, &row),
        QuickGroup::Parent => {
            let widths = &mut app.graph.strip.parent;
            *(if plan.parent_whole { &mut widths.0 } else { &mut widths.1 }) = width;
        }
        QuickGroup::Align => {
            let widths = &mut app.graph.strip.align;
            *(if plan.align_whole { &mut widths.0 } else { &mut widths.1 }) = width;
        }
    }
    (row.rect, moving)
}

/// The three FX-Map operations fold before the annotation buttons and routing Dot.
pub(super) fn pattern(ui: &mut Ui, annotations: &[(&'static str, CommandRef, &'static str)]) {
    use materialcraft_engine::core::PatternNodeKind;
    let tile = |kind: PatternNodeKind| QuickNodeTile {
        command: CommandRef::with_params("ui.graph.quickAdd", json!({"def": kind.native_id()})),
        icon: crate::pattern::kind::icon_name(kind),
        label: Some(kind.label()),
        node: Some(NodeType::Pattern(kind)),
    };
    let operations = [PatternNodeKind::Quadrant, PatternNodeKind::Switch, PatternNodeKind::Iterate].map(tile);
    let env = Env::of(ui);
    let control = env.tokens.size.control.sm;
    let width = (operations.len() + 1) as f32 * (control + env.tokens.space.gap.tight) + annotations.len() as f32 * control;
    // A horizontally scrolling bar offers its content more space than the viewport beside its trailing tools
    let fits = width <= ui.available_rect_before_wrap().intersect(ui.clip_rect()).width();
    Row::new().gap(Gap::None).show(ui, |ui, _| {
        if fits {
            for operation in &operations {
                show_tile(ui, operation);
                ui.add_space(env.tokens.space.gap.tight);
            }
        } else {
            more_tiles(ui, operations.iter());
        }
        for &(icon, ref command, label) in annotations {
            creation_button(ui, neutral_icon(&env, icon), command, Some(label));
        }
        show_tile(ui, &tile(PatternNodeKind::Dot));
    });
}

/// Unlike the toolbar's other glyphs, node art already includes the margin around the mark.
#[derive(craft_ui::contract::MemoProps)]
struct TileGlyph {
    icon: IconId,
}

impl Glyph for TileGlyph {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, mirrored: bool) {
        let square = Rect::from_center_size(rect.center(), Vec2::splat(tokens.size.control.sm));
        let direction = if mirrored { Direction::Rtl } else { Direction::Ltr };
        paint_icon(painter, tokens, direction, square, &IconSpec::svg(self.icon.clone()).data_color(color.into()));
    }
}

/// Annotation tools and routing dots sit directly on the toolbar, without a node swatch.
fn neutral_icon(env: &Env, name: &'static str) -> IconSpec<'static> {
    let icon = IconSpec::svg(IconId::new(name));
    if crate::appearance::is_graphite(env) { icon.data_color(rgba_color(crate::appearance::graphite::palette(env).toolbar_glyph).into()) } else { icon }
}

/// A tile takes one toolbar control's width with the node's icon.
fn show_tile(ui: &mut Ui, tile: &QuickNodeTile) {
    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let palette = NodePalette::from_style(&cx);
    let tone = tile.node.filter(|node| !node.is_routing_dot()).map(|node| palette.tone(node));
    let glyph = TileGlyph { icon: IconId::new(tile.icon) };
    let icon = if let Some(tone) = tone {
        let ink = palette.swatch_ink(tone, &cx);
        IconSpec::glyph(&glyph).data_color(DataColor::new(rgba_color(ink)))
    } else {
        neutral_icon(&env, tile.icon)
    };
    let ground = ui.painter().add(Shape::Noop);
    let rect = creation_button(ui, icon, &tile.command, tile.label);
    if let Some(tone) = tone {
        ui.painter().set(ground, Shape::rect_filled(rect, UiTokens::corner(env.tokens.shape.radius.button), rgba_color(tone)));
    }
}

fn creation_button(ui: &mut Ui, icon: IconSpec<'_>, command: &CommandRef, label: Option<&'static str>) -> Rect {
    let mut button = option_button(icon).variant(Variant::Custom(NODE_TILE)).command(command.clone());
    if let Some(label) = label {
        button = button.label(tr(label)).tooltip(tr(label));
    }
    button.show(ui).response.rect
}

/// The "more" button of a folded group: two arrows, named `label`.
fn more_button(ui: &mut Ui, label: &'static str, popup: PopupKind) -> egui::Response {
    option_button(IconSpec::svg(IconId::new("mc-overflow"))).label(label).tooltip(label).popup(popup).show(ui).response
}

/// The tiles the strip has no room for, as a menu of their commands.
fn more_tiles<'a>(ui: &mut Ui, tiles: impl Iterator<Item = &'a QuickNodeTile> + Clone) {
    let label = tr("More nodes");
    let button = more_button(ui, label, PopupKind::Menu);
    crate::toolbar::dropdown::show(ui, label, &button, |ui| {
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let cx = StyleCx::of_env(&ctx, &env);
        let palette = NodePalette::from_style(&cx);
        for tile in tiles.clone() {
            let badge = tile.node.map(|node| NodeBadge::new(node, &palette, &cx));
            let icon = badge.as_ref().map_or_else(|| IconSpec::svg(IconId::new(tile.icon)), |badge| badge.icon());
            let mut item = MenuItem::command(tile.command.clone()).icon(icon);
            if let Some(label) = tile.label {
                item = item.label(tr(label));
            }

            let _ = item.show(ui);
        }
    });
}

/// The parent size, folded to its caption and a button that opens it.
fn folded_parent_size(app: &mut MaterialCraftApp, ui: &mut Ui) {
    super::toolbar::parent_size_label(ui).elide(Elide::End).show(ui);
    let label = tr("Show the parent size");
    let button = more_button(ui, label, PopupKind::Dialog);
    if button.clicked() {
        app.graph.parent_size_open = !app.graph.parent_size_open;
    }

    let mut open = app.graph.parent_size_open;
    let popup = Popover::new(tr("Parent Size"), Bind::bound(&mut open)).opened_by(&button);
    let _ = dialog::popover(ui, popup).show(ui, |ui, _| parent_size(app, ui));
    app.graph.parent_size_open = open;
}

/// The alignment tools, folded to a button that opens them in a panel, which stays open while they are used.
fn folded_alignment_tools(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let label = tr("More alignment tools");
    let button = more_button(ui, label, PopupKind::Dialog);
    if button.clicked() {
        app.graph.alignment_open = !app.graph.alignment_open;
    }

    let mut open = app.graph.alignment_open;
    let popup = Popover::new(tr("Node Alignment Tools"), Bind::bound(&mut open)).opened_by(&button);
    let _ = dialog::popover(ui, popup).show(ui, |ui, _| alignment_panel(app, ui));
    app.graph.alignment_open = open;
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARENT: (f32, f32) = (270.0, 120.0);
    const ALIGN: (f32, f32) = (330.0, 110.0);

    /// Guards the folding order and the row's width: a group folds only when the row needs it, and what is left fits.
    #[test]
    fn a_narrow_row_folds_the_alignment_tools_then_the_parent_size_then_tiles() {
        let at = |width| QuickStripPlan::fit(width, 32, 25.0, 16.0, Some(PARENT), Some(ALIGN));
        let (wide, less, narrow, tight) = (at(1500.0), at(1250.0), at(1050.0), at(700.0));
        assert!(wide.align_whole && wide.parent_whole && wide.tiles == 32);
        assert!(!less.align_whole && less.parent_whole && less.tiles == 32);
        assert!(!narrow.parent_whole && narrow.tiles == 32);
        assert!(tight.tiles > 0 && tight.tiles < 32);
        assert!(16.0 + (tight.tiles + 1) as f32 * 25.0 + PARENT.1 + ALIGN.1 <= 700.0, "the tiles and their More button fit beside the folded groups");
        assert_eq!(at(0.0).tiles, 0);
    }
}
