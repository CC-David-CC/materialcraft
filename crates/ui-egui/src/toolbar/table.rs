//! Editor tables have field captions above the rows, with no action on the captions.

use std::hash::Hash;

use craft_behavior::ItemSource;
use craft_ui::contract::{ColumnSpec, ItemFn, ShowCollection};
use craft_ui::display::{Elide, Text};
use craft_ui::fonts::FontRef;
use craft_ui::list::HoverTint;
use craft_ui::primitives::DocRun;
use craft_ui::runtime::env::{Env, with_values};
use craft_ui::style::{DataColor, StyleCx, TypeRole, rgba_color};
use craft_ui::table::Table;
use egui::{Color32, Response, Shape, Ui};

/// Suppress the hover tint behind each editor. Keep selection, keyboard focus,
/// drag indicators and the popup's own highlight.
pub(crate) fn show<C: ShowCollection>(ui: &mut Ui, table: C, source: &dyn ItemSource<C::Key>, row: &mut ItemFn<'_, C>) -> C::Output {
    if !crate::appearance::is_graphite(&Env::of(ui)) {
        return table.show_items(ui, source, row);
    }
    with_values(
        ui,
        |values| {
            values.set(HoverTint::new(DataColor::new(Color32::TRANSPARENT)));
        },
        |ui| table.show_items(ui, source, row),
    )
}

/// Keep the column names and plain labels in the accessibility tree without adding
/// a focus stop or a column action to a static heading.
pub(crate) fn captions<K: Clone + Eq + Hash + Send + Sync + 'static>(ui: &Ui, name: &str, columns: Vec<ColumnSpec>) -> Table<'static, K> {
    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let state = &env.tokens.color.state;
    let layers = crate::appearance::is_graphite(&env).then(|| [rgba_color(state.hover), rgba_color(state.pressed)]);
    let headings: Vec<_> = columns
        .iter()
        .filter(|column| !column.sortable && !column.resizable && !column.movable && !column.hideable && column.remove.is_none())
        .map(|column| (column.key.clone(), column.header.clone()))
        .collect();

    let mut table = Table::new(name.to_owned(), columns).plain_header_menu(true);
    for (key, heading) in headings {
        let text = if layers.is_some() && !heading.as_str().is_empty() {
            // ListRow insets each hosted editor by one control pad. Its header gets the entire cell.
            let size = cx.tokens.typography.get(TypeRole::Label).size;
            let ink = DataColor::new(rgba_color(cx.tokens.color.text.muted));
            let run = DocRun::new(heading.as_str(), FontRef::proportional(), size, ink).indent(cx.control().pad_x);
            Text::spans(&[run])
        } else {
            Text::new(heading)
        };
        table = table.header_field(key, text.role(TypeRole::Label).elide(Elide::End), move |cell| {
            if let Some(layers) = layers {
                clear_header_hover(&cell, layers);
            }
        });
    }
    table
}

// Craft's header part paints a state layer even under a hosted, non-interactive
// label. Remove only that cell's fill. Row and field feedback stay untouched.
fn clear_header_hover(cell: &Response, colors: [Color32; 2]) {
    if !cell.ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| cell.rect.contains(p))) {
        return;
    }
    cell.ctx.graphics_mut(|layers| {
        let Some(list) = layers.get_mut(cell.layer_id) else { return };
        let index = list
            .all_entries()
            .position(|entry| matches!(&entry.shape, Shape::Rect(r) if r.rect == cell.rect && r.stroke.is_empty() && colors.contains(&r.fill)));
        if let Some(index) = index {
            list.reset_shape(egui::layers::ShapeIdx(index));
        }
    });
}
