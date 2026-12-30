//! Shared styling for the Explorer, Library and Scene Browser trees.

use std::hash::Hash;

use craft_behavior::ItemSource;
use craft_ui::contract::{CollectionResponse, ShowCollection as _, ShownRow};
use craft_ui::list::{HueTarget, LabelLeast, List, ListRow, RowEvent, SelectedTint, TreeLeaves};
use craft_ui::runtime::env::{Env, with_values};
use craft_ui::style::{DataColor, StyleCx, rgba_color};
use egui::{Color32, Rect, Shape, Stroke, Ui};

pub(crate) const DISCLOSURE_STROKE: f32 = 1.6;

// Leave clearance for the chevron and span its empty slot on a leaf
const GROUP_ARM_ICONS: f32 = 0.4;
pub(crate) const LEAF_ARM_ICONS: f32 = 1.4;

/// The title already carries the full accent on light panels. Tint only the selected
/// navigation row and keep its label, branch and disclosure in the panel's primary ink.
pub(crate) fn selection_tint(fill: craft_theme::Rgba) -> SelectedTint {
    SelectedTint::new(DataColor::new(rgba_color(fill)))
}

fn selected_ink(env: &Env) -> craft_theme::Rgba {
    let text = &env.tokens.color.text;
    if crate::appearance::accent_dock(env) { text.normal } else { text.on_selected }
}

/// Keep the shared list's row layout, hit targets, rename editor and focus rings.
/// Reserve the disclosure column for leaves too. The list paints hover and selection over the full row.
pub(crate) fn tree<K: Clone + Eq + Hash + Send + Sync + 'static>(
    ui: &mut Ui,
    list: List<'_, K>,
    rows: &dyn ItemSource<K>,
    row: impl Fn(usize) -> ListRow<'static>,
) -> CollectionResponse<K, RowEvent> {
    let env = Env::of(ui);
    if !crate::appearance::is_graphite(&env) {
        return list.show_items(ui, rows, &mut |_, cx| row(cx.at));
    }

    let layer = ui.layer_id();
    let start = ui.ctx().graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0));
    let colors = &env.tokens.color;
    let muted = DataColor::new(rgba_color(colors.text.muted));
    let control = StyleCx::of_env(ui.ctx(), &env).control();
    let rtl = env.view().direction().is_rtl();
    let mut disclosures = Vec::new();
    let mut links = branch_links(rows);
    let show = |ui: &mut Ui| {
        list.tree_leaves(TreeLeaves::Aligned).show_items(ui, rows, &mut |_, cx| {
            // On narrow splits, elide the name before it runs behind the scrollbar
            let item = row(cx.at).label_least(LabelLeast::Short);

            // Selected icons need the lighter row's own foreground
            let item = if cx.row.selected { item } else { item.hue(muted, HueTarget::Icon) };
            links[cx.at].selected = cx.row.selected;
            if rows.has_children(cx.at) {
                let offset = control.pad_x + (cx.depth as f32 + 0.5) * control.icon;
                let x = if rtl { cx.rect.right() - offset } else { cx.rect.left() + offset };
                let center = egui::pos2(x, cx.rect.center().y);
                let ink = if cx.row.selected { selected_ink(&env) } else { colors.accent.fill };
                disclosures.push((Rect::from_center_size(center, egui::Vec2::splat(control.icon)), rgba_color(ink)));
            }
            item
        })
    };
    let out = if crate::appearance::accent_dock(&env) {
        with_values(
            ui,
            |values| {
                values.set(selection_tint(crate::appearance::graphite::palette(&env).accent.tree_selection));
            },
            show,
        )
    } else {
        show(ui)
    };

    ui.ctx().graphics_mut(|layers| {
        let Some(shapes) = layers.get_mut(layer) else { return };
        for i in start..shapes.next_idx().0 {
            shapes.mutate_shape(egui::layers::ShapeIdx(i), |clipped| {
                tree_shape(&mut clipped.shape, &disclosures);
            });
        }
    });
    branches(ui, &env, rows, &out.shown, &links);
    out
}

/// Links between visible tree rows, including siblings separated by an expanded subtree.
#[derive(Clone, Copy, Default)]
pub(crate) struct Branch {
    pub(crate) parent: Option<usize>,
    pub(crate) continues: bool,
    selected: bool,
}

/// Keep the last row at each depth on the current path. A peer continues its branch
/// through the preceding subtree, even if those descendants are scrolled out of view.
pub(crate) fn branch_links<K>(rows: &dyn ItemSource<K>) -> Vec<Branch> {
    let mut links = vec![Branch::default(); rows.len()];
    let mut path: Vec<usize> = Vec::new();
    for at in 0..rows.len() {
        let depth = rows.depth(at);
        if let Some(&peer) = path.get(depth) {
            links[peer].continues = true;
        }
        path.truncate(depth);
        links[at].parent = path.last().copied();
        path.push(at);
    }
    links
}

/// Keep the elbow to the left of the disclosure, at the same column for every sibling.
/// The list retains all hit areas, focus and drag handling.
fn branches<K: Eq>(ui: &Ui, env: &Env, rows: &dyn ItemSource<K>, shown: &[ShownRow<K>], links: &[Branch]) {
    let control = StyleCx::of_env(ui.ctx(), env).control();
    let colors = &env.tokens.color;
    let rtl = env.view().direction().is_rtl();
    for item in shown {
        let Some(at) = rows.index_of(&item.key) else { continue };
        let depth = rows.depth(at);
        if depth == 0 || !item.visible_rect.is_positive() {
            continue;
        }

        // A deep tree gives up its indent before the icon and label. Leave compressed rows clear
        let disclosure = control.pad_x + (depth as f32 + 0.5) * control.icon;
        let label = env.tokens.size.control.sm;
        if disclosure + 1.5 * control.icon + control.gap + label + control.pad_x > item.rect.width() {
            continue;
        }

        let painter = ui.painter().with_clip_rect(item.visible_rect);
        let column = |depth: usize| {
            let offset = control.pad_x + (depth as f32 - 0.5) * control.icon;
            if rtl { item.rect.right() - offset } else { item.rect.left() + offset }
        };
        let x = column(depth);
        let ink = if links[at].selected { selected_ink(env) } else { colors.line.control_edge };
        let stroke = egui::Stroke::new(env.tokens.stroke.thin, rgba_color(ink));
        let mut parent = links[at].parent;
        while let Some(ancestor) = parent {
            let depth = rows.depth(ancestor);
            if depth > 0 && links[ancestor].continues {
                painter.vline(column(depth), item.rect.y_range(), stroke);
            }
            parent = links[ancestor].parent;
        }
        let arm = control.icon * if rows.has_children(at) { GROUP_ARM_ICONS } else { LEAF_ARM_ICONS };
        branch(&painter, item.rect, x, if rtl { -arm } else { arm }, links[at].continues, stroke);
    }
}

/// Shared elbow and continuation for an indented item in a tree or template group.
pub(crate) fn branch(painter: &egui::Painter, rect: Rect, x: f32, arm: f32, continues: bool, stroke: Stroke) {
    let y = rect.center().y;
    let end = if continues { rect.bottom() } else { y };
    painter.vline(x, rect.top()..=end, stroke);
    painter.hline(x.min(x + arm)..=x.max(x + arm), y, stroke);
}

fn tree_shape(shape: &mut Shape, disclosures: &[(Rect, Color32)]) {
    match shape {
        Shape::Vec(shapes) => {
            for shape in shapes {
                tree_shape(shape, disclosures);
            }
        }
        // Preserve the disclosure's animation and direction when drawing its chevron
        // A feathered triangle carries an inner and outer vertex for each corner
        Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() && matches!(mesh.vertices.len(), 3 | 6) => {
            let bounds = mesh.calc_bounds();
            let Some((_, ink)) = disclosures.iter().find(|(slot, _)| slot.contains_rect(bounds)) else { return };
            let corners = mesh.vertices.chunks_exact(mesh.vertices.len() / 3).map(|pair| pair[0].pos.lerp(pair[pair.len() - 1].pos, 0.5));
            *shape = Shape::line(corners.collect(), Stroke::new(DISCLOSURE_STROKE, *ink));
        }
        _ => {}
    }
}
