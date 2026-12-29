//! The Library has folder tools, display options and search above a resizable category tree and results pane.
//! The editor strip opens on request to edit a folder or filter. Drag an entry into the graph, or double-click
//! it to add it. Entries the open graph cannot take and unimplemented library nodes are dimmed.

use std::collections::HashMap;

use std::sync::Arc;

use craft_behavior::dock::SplitSize;
use craft_behavior::{Axis, DisplayOrder, EditEvent, IconId, ItemSource, Selection, SelectionChange};
use craft_theme::variant::Tone;
use craft_theme::{Rgba, Tokens};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    ActivateOn, Bind, CollectionEvent, Gap, LeadSource, ListDrag, Pad, PopupKind, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    SizeLimits, Sizing, Trigger,
};
use craft_ui::display::Divider;
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{HoverTint, List, ListRow, RowInk, ThumbAspect, ThumbPoints, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::{ContentPainterCx, IconSpec, Priority, StrokeWidth, TextureState, ThumbPaint, ThumbRequest, Thumbnails};
use craft_ui::runtime::env::{Env, ListItemMotion, with_values};
use craft_ui::style::{DataColor, StyleCx, SurfaceKind, TokenGroup, rgba_color};
use craft_ui::text::TextField;
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, CaptionType, GridZoom, PictureEdge, Tile, TileBadge, TileGrid, TileStatus};
use egui::{Rect, Response, Ui, vec2};
use materialcraft_engine::node_library::CATEGORIES;
use materialcraft_engine::{LibraryCanvas, LibraryEntry, LibraryItem};

use crate::MaterialCraftApp;
use crate::appearance::motion;
use crate::function::library::FunctionLibraryDrag;
use crate::graph::{LibraryDrag, NodePalette, NodeType};
use crate::i18n::{tr, trf};
use crate::state::LibraryIcons;
use crate::thumbs::{LibraryThumb, Thumbs};

mod editor_strip;
mod filter_rule;
mod library_target;
mod library_tile_face;
pub(crate) use library_tile_face::{icon_art as asset_glyph, picture as asset_picture, template_fill};
mod library_types;
mod library_user_items;
mod rule_field;
mod rule_match;
mod rule_scope;
mod tree_actions;
mod user_item;
mod user_item_kind;

pub use filter_rule::FilterRule;
pub(crate) use library_target::LibraryTarget;
pub use library_types::LibraryTypes;
pub use library_user_items::{LibraryUserItems, USER_PREFIX};
pub use rule_field::RuleField;
pub use rule_match::RuleMatch;
pub use rule_scope::RuleScope;
pub use user_item::UserItem;
pub use user_item_kind::UserItemKind;

/// The category key of the Favorites row
pub(crate) const FAVORITES: &str = "@favorites";

/// The panes of the library's split area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LibraryPane {
    /// The category tree.
    Tree,
    /// The entries as tiles or rows.
    Tiles,
}

/// The accent of an entry's tile by category: data colours, one set for every theme.
#[derive(Clone, Debug, TokenGroup)]
#[group(path = "materialcraft.library")]
pub(crate) struct CategoryColors {
    /// Graph items, atomic and FX-Map nodes, and anything unknown.
    neutral: Rgba,
    /// Functions and values.
    function: Rgba,
    /// Pattern generators.
    pattern: Rgba,
    /// Noise generators.
    noise: Rgba,
    /// Filters.
    filter: Rgba,
    /// Material filters and PBR materials.
    material: Rgba,
    /// Mesh-based generators.
    mesh: Rgba,
    /// Spline and path tools.
    spline: Rgba,
    /// 3D view tools.
    view: Rgba,
}

impl CategoryColors {
    /// The group's values; the same for every theme.
    fn derive(_: &Tokens) -> Self {
        Self {
            neutral: Rgba::rgb(0x5c, 0x62, 0x6e),
            function: Rgba::rgb(0x4a, 0x5a, 0x8a),
            pattern: Rgba::rgb(0xb3, 0x5a, 0x2c),
            noise: Rgba::rgb(0xa8, 0x3c, 0x34),
            filter: Rgba::rgb(0x3b, 0x7f, 0x4c),
            material: Rgba::rgb(0x3a, 0x66, 0xb0),
            mesh: Rgba::rgb(0x7a, 0x4f, 0x9e),
            spline: Rgba::rgb(0x2f, 0x86, 0x8a),
            view: Rgba::rgb(0x8a, 0x76, 0x2f),
        }
    }

    /// The accent of an entry category.
    fn of(&self, category: &str) -> Rgba {
        match category.split('/').next().unwrap_or("") {
            "Function nodes" | "Functions" | "MCF functions" | "Values" => self.function,
            "Texture generators" if category.ends_with("Patterns") => self.pattern,
            "Texture generators" => self.noise,
            "Filters" => self.filter,
            "Material filters" | "PBR materials" => self.material,
            "Mesh-based generators" => self.mesh,
            "Spline & Path tools" => self.spline,
            "3D view" => self.view,
            _ => self.neutral,
        }
    }
}

/// The icon of a tree row: a user filter's funnel, a user folder's folder, else the category's own.
fn tree_icon(app: &MaterialCraftApp, key: &str) -> IconId {
    match app.ui.library_user.get(key) {
        Some(item) if item.is_filter() => IconId::new("mc-filter"),
        Some(_) => IconId::new("folder"),
        None => category_icon(key),
    }
}

/// Choose the icon for a known category or fall back to a folder.
fn category_icon(category: &str) -> IconId {
    IconId::new(match category {
        FAVORITES => "star",
        "Graph items" => "flow-arrow",
        "Atomic nodes" => "web_colors",
        "FX-Map nodes" | "Material filters/Effects" => "sparkles",
        "Function nodes" => "function",
        "Texture generators" => "dice-five",
        "Texture generators/Noises" => "cloud",
        "Texture generators/Patterns" => "checkerboard",
        "Filters" => "adjustments",
        "Filters/Adjustments" => "circle-half-tilt",
        "Filters/Blending" | "Material filters/Blending" => "blend",
        "Filters/Blurs" => "droplet",
        "Filters/Channels" => "layers",
        "Filters/Effects" => "wand",
        "Filters/Normal map" => "compass",
        "Filters/Tiling" => "grid",
        "Filters/Transforms" | "Material filters/Transforms" => "bounding-box",
        "Material filters" => "sphere",
        "Material filters/1-click" => "cursor-click",
        "Material filters/PBR utilities" => "wrench",
        "Material filters/Scan processing" => "scan",
        "Mesh-based generators" => "pentagon",
        "Mesh-based generators/Mask generators" => "cube-transparent",
        "Mesh-based generators/Weathering" => "cloud-rain",
        "Mesh-based generators/Utilities" => "toolbox",
        "Spline & Path tools" | "Spline & Path tools/Spline tools" => "spline",
        "Spline & Path tools/Path tools" => "path",
        "MCF functions" => "math-operations",
        "Functions" => "wave-sine",
        "3D view" => "globe",
        "3D view/HDRI environments" => "globe-hemisphere-west",
        "3D view/HDRI tools" => "sun",
        "PBR materials" => "contrast",
        "Values" => "hash",
        _ => match category.split('/').next().unwrap_or("") {
            "Function nodes" | "MCF functions" | "Values" => "open",
            "Functions" => "wave-sine",
            "PBR materials" => "circle",
            _ => "folder",
        },
    })
}

/// The icon of an entry without a picture: its own for the graph items, else its category's.
pub(crate) fn entry_icon(entry: &LibraryEntry) -> IconId {
    match &entry.item {
        LibraryItem::Comment => IconId::new("mc-comment"),
        LibraryItem::Frame => IconId::new("mc-frame"),
        LibraryItem::Pin => IconId::new("mc-pin"),
        LibraryItem::Node { def } if entry.missing.is_none() => NodeType::Material(def).icon().unwrap_or_else(|| category_icon(&entry.category)),
        LibraryItem::Operation { operation } => IconId::new(crate::function::library::operation_icon(operation)),
        LibraryItem::Pattern { kind } => crate::pattern::kind::icon(*kind),
        _ => category_icon(&entry.category),
    }
}

/// The library's entries for the open session; the session shares one list until its packages change.
pub(crate) fn entries(app: &mut MaterialCraftApp) -> Arc<Vec<LibraryEntry>> {
    app.session.library_entries()
}

const TINY_PICTURE_POINTS: f32 = 20.0;

/// The size of a tile's picture in each view, in points. Large follows the theme's large thumbnail token
/// and Medium has a fixed picture size. Small and Tiny cells include room beside the picture when labels are shown.
fn picture_size(icons: LibraryIcons, labels: bool, large_points: f32) -> egui::Vec2 {
    const MEDIUM_PICTURE_POINTS: f32 = 52.0;
    const SMALL_PICTURE_POINTS: f32 = 30.0;
    const SMALL_LABELED_CELL_POINTS: egui::Vec2 = vec2(150.0, 34.0);
    const TINY_LABELED_CELL_POINTS: egui::Vec2 = vec2(146.0, TINY_PICTURE_POINTS);

    match (icons, labels) {
        // Keep Large a full point above Medium even when the theme specifies a smaller size
        (LibraryIcons::Large, _) => egui::Vec2::splat(large_points.max(MEDIUM_PICTURE_POINTS + 1.0)),
        (LibraryIcons::Medium, _) => egui::Vec2::splat(MEDIUM_PICTURE_POINTS),
        (LibraryIcons::Small, true) => SMALL_LABELED_CELL_POINTS,
        (LibraryIcons::Small, false) => egui::Vec2::splat(SMALL_PICTURE_POINTS),
        (LibraryIcons::Tiny, true) => TINY_LABELED_CELL_POINTS,
        (LibraryIcons::Tiny, false) => egui::Vec2::splat(TINY_PICTURE_POINTS),
    }
}

/// Whether the view paints each name beside its picture.
fn names_beside(icons: LibraryIcons) -> bool {
    matches!(icons, LibraryIcons::Small | LibraryIcons::Tiny)
}

const NAME_LINES: u8 = 2;
const CAPTION: CaptionType = CaptionType::Body;

/// The grid of library tiles, before its entries and events, with the picture size and captions for the chosen view.
fn tile_grid<'a>(env: &Env, icons: LibraryIcons, labels: bool, size: egui::Vec2) -> TileGrid<'a, String> {
    // Zoom preserves fractional theme sizes and wide cells beyond the maximum thumbnail size
    let base = ThumbPoints::new(size.x.round() as u16);
    let graphite = crate::appearance::is_graphite(env);
    // The grid adds its own inset around bare pictures. Keep the full Tiny row as tall as List.
    let height = if graphite && icons == LibraryIcons::Tiny { LIST_ROW - 2.0 * env.tokens.space.gap.tight } else { size.y };

    let grid = TileGrid::<String>::new(tr("Library entries"))
        .thumb_size(ThumbSize::Custom(base))
        .zoom(GridZoom::Fixed(f64::from(size.x / f32::from(base.get()))))
        .aspect(size.x / height.max(1.0));
    let grid = if graphite { grid.picture_edge(PictureEdge::Fill) } else { grid };
    if labels && !names_beside(icons) { grid.name_lines(NAME_LINES).caption_type(CAPTION) } else { grid.caption(CaptionPlace::None) }
}

fn asset_hover(env: &Env) -> egui::Color32 {
    rgba_color(if crate::appearance::is_graphite(env) { crate::appearance::graphite::palette(env).asset_hover } else { env.tokens.color.state.hover })
}

/// A gallery can show a tile on its own, without the grid applying its caption and edge.
pub(crate) fn asset_tile<'a>(name: String) -> Tile<'a> {
    Tile::new(name).flat_thumbnail().picture_edge(PictureEdge::Fill).name_lines(NAME_LINES).caption_type(CAPTION)
}

/// Use the thumbnail's own rounded edge, without a square frame around it.
pub(crate) fn asset_row<'a>(row: ListRow<'a>, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> ListRow<'a> {
    row.thumb_inked(ThumbSize::Custom(ThumbPoints::new(LIST_ROW as u16)), move |cx, rect, _| {
        paint(cx, rect);
        false
    })
}

/// Measure one large tile including its caption, excluding any space between tiles.
pub(crate) fn large_tile(ui: &Ui) -> egui::Vec2 {
    let env = Env::of(ui);
    let thumbs = env.tokens.size.thumb;
    let picture = picture_size(LibraryIcons::Large, true, thumbs.lg);

    // A standalone Tile measures its caption and padding around the card-size square
    let card = asset_tile(String::new()).measure_in(ui, craft_behavior::Proposal::Ideal);
    card - egui::Vec2::splat(thumbs.card) + picture
}

/// The Library and the template picker share a canvas and control fades.
/// Leave menus and navigation outside this scope for immediate feedback.
pub(crate) fn asset_pane<R>(ui: &mut Ui, rect: Rect, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let env = Env::of(ui);
    ui.painter().rect_filled(rect, 0, rgba_color(env.tokens.color.surface.canvas));
    asset_feedback(ui, draw)
}

/// Home's template strip sits on the dialog surface and shares the Library's tile feedback.
pub(crate) fn asset_feedback<R>(ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let env = Env::of(ui);
    if !crate::appearance::is_graphite(&env) {
        return draw(ui);
    }

    with_values(
        ui,
        |values| {
            values.set(ListItemMotion::Control);
            values.set(HoverTint::new(DataColor::new(asset_hover(&env))));
        },
        draw,
    )
}

/// The room the library's panes need: the tree one control wide, the tiles one tile column.
fn pane_minimums(ui: &Ui, icons: LibraryIcons, labels: bool) -> (f32, f32) {
    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let size = picture_size(icons, labels, cx.tokens.size.thumb.lg);
    let bar = cx.scroll_bar().thickness;
    (cx.control().height + bar, tile_grid(&env, icons, labels, size).column_width(ui) + bar)
}

/// Draw the shared library tree and search results for the active editor, with the editor strip of the selected row
/// under both panes while it is open.
///
/// Every pass applies only the events its own widgets reported, so a second pass in a frame adds nothing twice.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let target = Arc::new(LibraryTarget::of(app));
    let all = entries(app);

    // A category saved under its old name keeps working
    let current = materialcraft_engine::node_library::current_category(&app.ui.library_category);
    if current != app.ui.library_category {
        app.ui.library_category = current.to_owned();
    }

    Stack::new().fill().gap(Gap::None).show(ui, |ui, _| {
        Stack::new().fill().show(ui, |ui, _| panes(app, ui, &all, &target));
        if app.ui.library_editor && !app.ui.library_category.is_empty() {
            editor_strip::show(app, ui);
        }
    });
}

/// The category tree and the tiles side by side, split by a divider the user drags.
fn panes(app: &mut MaterialCraftApp, ui: &mut Ui, all: &Arc<Vec<LibraryEntry>>, target: &Arc<LibraryTarget>) {
    let (tree_min, tiles_min) = pane_minimums(ui, app.ui.prefs.library_icons, app.ui.prefs.library_labels);
    let room = ui.available_width();

    // In Dark the search toolbar can fold into More before we narrow the tree.
    // Always leave room for a full tile, and honor an explicit divider position.
    let env = Env::of(ui);
    let graphite = crate::appearance::is_graphite(&env);
    let tokens = &env.tokens;
    let tree_tools = 3.0 * tokens.size.control.sm + 2.0 * tokens.space.gap.tight + 2.0 * tokens.space.pad.control;
    let tree_min = tree_min.max(tree_tools);
    let width = if app.ui.library_tree_width > 0.0 {
        app.ui.library_tree_width
    } else {
        let (tree, buttons) = if graphite { (GRAPHITE_TREE_WIDTH, 1) } else { (TREE_WIDTH, 4) };
        let results = tiles_min.max(tools_width(tokens, buttons)) + tokens.size.pane.gap;
        (room - results).clamp(tree_min, tree.max(tree_min))
    };
    let limits = move |pane: &LibraryPane| {
        SizeLimits::at_least(match pane {
            LibraryPane::Tree => vec2(tree_min, 0.0),
            LibraryPane::Tiles => vec2(tiles_min, 0.0),
        })
    };
    let stripless = |_: &LibraryPane| true;
    let rules = FrameRules::new(&limits).stripless(&stripless);

    // Only the two pane minimums affect the split rules
    let revision = u128::from(tree_min.to_bits()) << 32 | u128::from(tiles_min.to_bits());
    let mut heading = Rect::NOTHING;
    let split = SplitArea::pair(tr("Library"), Axis::X, (LibraryPane::Tree, LibraryPane::Tiles), SplitSize::FixedFirst(width), rules, revision)
        .divider_label(tr("Library divider"))
        .show(ui, |ui, body| {
            for (pane, rect) in body.group_frames::<LibraryPane>() {
                let surface = if graphite { SurfaceKind::Panel } else { SurfaceKind::Canvas };
                Stack::new().surface(surface).gap(Gap::None).show_at(ui, rect, |ui, _| match pane {
                    LibraryPane::Tree => {
                        heading =
                            crate::toolbar::section(ui, "Library folder tools").show(ui, |ui, _| tree_actions::toolbar_buttons(app, ui)).output.response.rect;
                        // Widget IDs retain a debug description of every distinct filter revision
                        let version = egui::util::hash((
                            app.session.document_id,
                            app.session.revision(),
                            app.session.library_generation(),
                            &app.ui.library_category,
                            &app.ui.library_expanded,
                            app.ui.library_favorites.len(),
                            &app.ui.library_user,
                            &app.ui.library_tree_menu,
                            &app.ui.library_reveal,
                            &app.ui.prefs.language,
                        ));
                        Stack::new().fill().show(ui, |ui, _| {
                            crate::docking::list_body(ui, |ui| {
                                let tree = CategoryTree { version, app, entries: all };
                                craft_ui::contract::MemoView::new("library-categories", tree, |tree, ui| category_tree(tree.app, ui, tree.entries)).show(ui);
                            });
                        });
                    }
                    LibraryPane::Tiles => {
                        search_bar(app, ui, target);
                        Stack::new()
                            .fill()
                            .show(ui, |ui, _| asset_pane(ui, ui.max_rect(), |ui| crate::docking::list_body(ui, |ui| items(app, ui, all, target))));
                    }
                });
            }
        });

    if heading.is_positive() {
        crate::toolbar::content_divider(ui, split.output.edit.response.rect.with_min_y(heading.bottom()));
    }
    for event in split.output.pair_size() {
        if let Some(SplitSize::FixedFirst(first)) = event.value() {
            app.ui.library_tree_width = *first;
        }
    }
    if split.output.reset.is_some() {
        app.ui.library_tree_width = 0.0;
    }
}

/// Preferred category widths before the tile column and search constraints apply.
const GRAPHITE_TREE_WIDTH: f32 = 154.0;
const TREE_WIDTH: f32 = 185.0;

/// Allow for the search glyph and a short query before the buttons.
fn tools_width(tokens: &Tokens, buttons: u8) -> f32 {
    f32::from(buttons) * (tokens.size.control.sm + tokens.space.gap.tight) + 2.0 * tokens.space.pad.control + 2.5 * tokens.size.control.sm
}

fn search_bar(app: &mut MaterialCraftApp, ui: &mut Ui, target: &LibraryTarget) {
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let width = ui.available_width() + tokens.stroke.thin;
    let buttons = (2..=4).rev().find(|&n| width >= tools_width(tokens, n)).unwrap_or(1);
    // Multi-row bars provide a bounded row, so the search field uses only the space the actions leave.
    let rows = std::num::NonZeroU8::MIN.saturating_add(1);
    crate::toolbar::section(ui, "Library tools").rows(rows).pad(Pad::None).gap(Gap::None).show(ui, |ui, _| {
        let row = Row::new().fill_width().pad(Pad::Control).gap(Gap::Tight);
        let contents = |ui: &mut Ui, _: &mut craft_ui::contract::BodyCx<'_>| {
            let hint = match target.canvas {
                LibraryCanvas::Function => tr("Search functions"),
                LibraryCanvas::Pattern => tr("Search FX-Map nodes"),
                LibraryCanvas::Any | LibraryCanvas::Material | LibraryCanvas::View3d => tr("Search"),
            };
            let label = tr("Search the library");
            let mut search = TextField::search(label, Bind::bound(&mut app.ui.library_search)).tooltip(label).sizing(Sizing::FillWidth);
            if width >= tools_width(tokens, buttons) + tokens.size.control.sm {
                search = search.placeholder(hint);
            } else {
                // Leave space to read a short query. Escape still clears the field.
                search = search.clear_button(false);
            }
            search.show(ui);

            if buttons >= 2 {
                filter_menu(app, ui);
            }
            if buttons < 3 {
                let label = tr("More library tools");
                let more = crate::toolbar::option_button(IconId::new("mc-overflow")).label(label).tooltip(label).popup(PopupKind::Dialog).show(ui);
                let mut open = buttons == 1 && app.hooks.library_filter == Some(true);
                let (trigger, binding) = if open { (Trigger::Manual, Bind::bound(&mut open)) } else { (Trigger::Click, Bind::kept()) };
                let tools = craft_ui::popover::Popover::new(tr("More Library Tools"), binding).overlay(|layer| layer.opened_by(&more.response, trigger));
                crate::appearance::dialog::popover(ui, tools).show(ui, |ui, _| {
                    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                        if buttons == 1 {
                            filter_menu(app, ui);
                        }
                        favorite_button(app, ui);
                        view_actions(app, ui, true);
                    });
                });
                // When More was closed, its filter menu had no opportunity to consume a close.
                if buttons == 1 && app.hooks.library_filter == Some(false) && craft_ui::runtime::measure::effect(ui.ctx(), "Library filter menu") {
                    app.hooks.library_filter = None;
                }
            } else {
                favorite_button(app, ui);
                view_actions(app, ui, buttons == 4);
            }
        };
        if crate::appearance::is_graphite(&env) {
            // Centre the field and buttons on the same line as the adjacent folder tools.
            let height = tokens.size.control.sm + 2.0 * tokens.space.pad.control;
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
            row.center_line().pad_edges(craft_ui::contract::PadEdges::Inline).show_at(ui, rect, contents);
        } else {
            row.show(ui, contents);
        }
    });
}

fn favorite_button(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let selected = app.ui.library_selected.clone();
    let favorite = selected.as_ref().is_some_and(|id| app.ui.library_favorites.contains(id));
    let tooltip = if favorite { tr("Remove from favorites") } else { tr("Add to favorites") };
    let star = IconButton::new(IconId::new("mc-star")).label(tooltip).tooltip(tooltip).enabled(selected.is_some()).selected(favorite).show(ui);
    if star.clicked()
        && let Some(id) = selected
    {
        toggle_favorite(app, &id);
    }
}

/// Choose the view and show or hide the tile labels.
fn view_actions(app: &mut MaterialCraftApp, ui: &mut Ui, label_button: bool) {
    view_menu(app, ui, label_button);
    if !label_button {
        return;
    }
    let name = tr("Toggle icon label");
    let labels = app.ui.prefs.library_labels;
    if IconButton::new(IconId::new("captions")).label(name).tooltip(name).selected(labels).show(ui).clicked() {
        app.ui.prefs.library_labels = !labels;
    }
}

/// The views the view menu offers, in order: the label and what it sets (`None` for the list).
const VIEWS: [(&str, Option<LibraryIcons>); 5] = [
    ("Large Icons", Some(LibraryIcons::Large)),
    ("Medium Icons", Some(LibraryIcons::Medium)),
    ("Small Icons", Some(LibraryIcons::Small)),
    ("Tiny Icons", Some(LibraryIcons::Tiny)),
    ("List Icons", None),
];

/// The button that opens the menu of views: the four tile sizes and the list.
fn view_menu(app: &mut MaterialCraftApp, ui: &mut Ui, label_button: bool) {
    let name = tr("View modes");
    let glyph = if app.ui.prefs.library_list { "list" } else { "grid" };
    let opener = crate::toolbar::menu_tool(ui, IconButton::new(IconId::new(glyph)).label(name).tooltip(name)).show(ui);

    // Measurement must preserve the open menu and its shortcuts
    if !craft_ui::runtime::measure::effect(ui.ctx(), "Library view menu") {
        return;
    }

    crate::toolbar::dropdown::show(ui, name, &opener.response, |ui| {
        for (label, icons) in VIEWS {
            let current = match icons {
                Some(icons) => !app.ui.prefs.library_list && app.ui.prefs.library_icons == icons,
                None => app.ui.prefs.library_list,
            };
            if MenuItem::new(tr(label)).radio_mark(current).show(ui).ran {
                app.ui.prefs.library_list = icons.is_none();
                if let Some(icons) = icons {
                    app.ui.prefs.library_icons = icons;
                }
            }
        }

        Divider::horizontal().show(ui);
        if !label_button && MenuItem::new(tr("Toggle icon label")).check(app.ui.prefs.library_labels).show(ui).ran {
            app.ui.prefs.library_labels = !app.ui.prefs.library_labels;
        }
        if MenuItem::new(tr("Reload library")).show(ui).ran {
            app.run("library.reload", serde_json::json!({}));
        }
    });
}

/// Filter by type: the graph types the entries are for, as the reference's menu, then MaterialCraft's own availability
/// and canvas filters. Checking a type shows its entries from the whole library, so it leaves the selected category.
/// A `ui.library.filter` request opens or closes the menu through its `open` binding; it is cleared once the menu
/// reports closed.
fn filter_menu(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let filtered = app.ui.library_types.any() || !app.ui.library_show_missing || !app.ui.library_show_other;
    let filter = IconButton::new(IconId::new("mc-filter")).label(tr("Filter")).tooltip(tr("Filter by type..."));
    let funnel = crate::toolbar::selectable_menu_tool(ui, filter, filtered).show(ui).response;

    // Measurement must leave the filter request for the visible menu
    if !craft_ui::runtime::measure::effect(ui.ctx(), "Library filter menu") {
        return;
    }

    let request = app.hooks.library_filter;
    app.hooks.library_filter_shown = request.is_some();
    let mut want = request.unwrap_or(false);
    let closed = crate::toolbar::dropdown::bound(ui, tr("Filter"), &funnel, request.is_some().then_some(&mut want), |ui| {
        let checked = app.ui.library_types.checked();
        for (at, (label, checked)) in LibraryTypes::LABELS.into_iter().zip(checked).enumerate() {
            if MenuItem::new(tr(label)).check(checked).show(ui).ran {
                app.ui.library_types.flip(at);
                if !checked {
                    app.ui.library_category.clear();
                }
            }
        }

        Divider::horizontal().show(ui);
        let missing = app.ui.library_show_missing;
        if MenuItem::new(tr("Show nodes not in MaterialCraft yet")).check(missing).show(ui).ran {
            app.ui.library_show_missing = !missing;
        }
        let other = app.ui.library_show_other;
        if MenuItem::new(tr("Show nodes for other graph types")).check(other).show(ui).ran {
            app.ui.library_show_other = !other;
        }
    });

    if request == Some(false) || (request.is_some() && closed) {
        app.hooks.library_filter = None;
    }
}

/// Toggle an entry while bounding the saved favorites list.
fn toggle_favorite(app: &mut MaterialCraftApp, id: &str) {
    if let Some(index) = app.ui.library_favorites.iter().position(|favorite| favorite == id) {
        app.ui.library_favorites.remove(index);
    } else if app.ui.library_favorites.len() < 512 {
        app.ui.library_favorites.push(id.to_string());
    }
}

/// Persist the expansion state of one category.
fn set_open(app: &mut MaterialCraftApp, category: &str, open: bool) {
    if open {
        app.ui.library_expanded.insert(category.to_string());
    } else {
        app.ui.library_expanded.remove(category);
    }
}

/// How many entries a category holds, its sub-categories included
fn count(entries: &[LibraryEntry], category: &str) -> usize {
    entries.iter().filter(|entry| entry.category == category || entry.category.strip_prefix(category).is_some_and(|rest| rest.starts_with('/'))).count()
}

/// One row of the category tree.
struct CategoryRow {
    /// The category key the row selects.
    category: String,
    /// The translated name, or a user item's own name.
    label: String,
    /// 0 for a top category or a root folder, 1 for what sits under one.
    depth: usize,
    /// `Some(open)` for a row with rows under it.
    open: Option<bool>,
    /// The entries the category holds; `None` for a user folder or filter, which the tooltip does not count.
    count: Option<usize>,
}

/// The tree's rows in display order, keyed by category: Favorites, the known categories with the sub-categories and
/// user filters of the open ones, then the categories packages add in the order the entries first name them, then the
/// user's folders with their filters.
struct CategoryRows(Vec<CategoryRow>);

impl CategoryRows {
    /// The rows for `entries` under the app's expanded set.
    fn of(app: &MaterialCraftApp, entries: &[LibraryEntry]) -> Self {
        let row = |label: &str, category: &str, depth: usize, open: Option<bool>, count: usize| CategoryRow {
            category: category.to_string(),
            label: tr(label).to_string(),
            depth,
            open,
            count: Some(count),
        };
        let user = &app.ui.library_user;
        let users = |parent: &str, depth: usize, rows: &mut Vec<CategoryRow>| {
            for item in user.children(parent) {
                let key = LibraryUserItems::key(item.id);

                // Empty folders still need an expansion control
                let open = (!item.is_filter()).then(|| app.ui.library_expanded.contains(&key));
                rows.push(CategoryRow { category: key.clone(), label: item.name.clone(), depth, open, count: None });
                if open == Some(true) {
                    for child in user.children(&key) {
                        let child_key = LibraryUserItems::key(child.id);
                        rows.push(CategoryRow { category: child_key, label: child.name.clone(), depth: depth + 1, open: None, count: None });
                    }
                }
            }
        };

        let mut rows = vec![row("Favorites", FAVORITES, 0, None, app.ui.library_favorites.len())];
        for (top, subs) in CATEGORIES {
            let groups = !subs.is_empty() || user.children(top).next().is_some();
            let open = groups.then(|| app.ui.library_expanded.contains(*top));
            rows.push(row(top, top, 0, open, count(entries, top)));
            if open == Some(true) {
                for sub in *subs {
                    let category = format!("{top}/{sub}");
                    rows.push(row(sub, &category, 1, None, count(entries, &category)));
                }
                users(top, 1, &mut rows);
            }
        }

        let mut extra: Vec<&str> = Vec::new();
        for entry in entries {
            let top = entry.category.split('/').next().unwrap_or("");
            if !top.is_empty() && !CATEGORIES.iter().any(|(name, _)| *name == top) && !extra.contains(&top) {
                extra.push(top);
            }
        }

        rows.extend(extra.into_iter().map(|top| row(top, top, 0, None, count(entries, top))));
        users("", 0, &mut rows);
        CategoryRows(rows)
    }
}

impl DisplayOrder<String> for CategoryRows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> String {
        self.0[at].category.clone()
    }

    fn index_of(&self, key: &String) -> Option<usize> {
        self.0.iter().position(|row| &row.category == key)
    }

    fn depth(&self, at: usize) -> usize {
        self.0[at].depth
    }

    fn has_children(&self, at: usize) -> bool {
        self.0[at].open.is_some()
    }

    fn open(&self, at: usize) -> bool {
        self.0[at].open == Some(true)
    }
}

impl ItemSource<String> for CategoryRows {}

/// Draw known categories first, followed by categories supplied by packages.
#[derive(craft_ui::contract::MemoProps)]
struct CategoryTree<'a> {
    version: u64,
    #[memo_props(covered_by = "version", reason = "the tree reads the selected category, open rows and favorite count")]
    app: &'a mut MaterialCraftApp,
    #[memo_props(covered_by = "version", reason = "the library generation and the active package version cover the resolved entries")]
    entries: &'a [LibraryEntry],
}

fn category_tree(app: &mut MaterialCraftApp, ui: &mut Ui, entries: &[LibraryEntry]) {
    let rows = CategoryRows::of(app, entries);
    let selection = rows.index_of(&app.ui.library_category).map_or_else(Selection::default, |_| Selection::single(app.ui.library_category.clone()));
    let list = List::<String>::new(tr("Library categories"))
        .id(tree_actions::list_id())
        .tree(true)
        .select(SelectMode::Single)
        .selection(Bind::given(selection))
        .rename(true)
        .can_rename(|key| LibraryUserItems::is_user(key))
        .deletable(true);

    // Wait for the editor strip to take its share of the viewport
    let list = match app.ui.library_reveal.take() {
        Some((key, 0)) => list.reveal(key),
        Some((key, passes)) => {
            app.ui.library_reveal = Some((key, passes - 1));
            ui.ctx().request_repaint();
            list
        }
        None => list,
    };

    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    let out = crate::sidebar::tree(ui, list, &rows, |at| {
        let row = &rows.0[at];
        let name = &row.label;
        let item = ListRow::new(name.clone()).icon(IconSpec::svg(tree_icon(app, &row.category))).depth(row.depth);
        let item = match row.count {
            Some(count) => item.tooltip(trf("{name}: {count} entries", &[("name", name), ("count", &count)])),
            None => item,
        };
        match row.open {
            Some(open) => item.group(open).strong(!graphite),
            None => item,
        }
    });

    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), by, .. } => {
                if let Some(category) = keys.last() {
                    if app.ui.library_category != *category {
                        app.ui.library_editor = false;
                        app.ui.library_category = category.clone();
                    }
                    let closed_group = rows.0.iter().any(|row| &row.category == category && row.open == Some(false));
                    if matches!(by, LeadSource::Pointer) && closed_group {
                        set_open(app, category, true);
                    }
                }
            }
            CollectionEvent::Picked { key, .. } => {
                if let Some(open) = rows.0.iter().find(|row| row.category == key).and_then(|row| row.open) {
                    set_open(app, &key, !open);
                }
            }
            CollectionEvent::Open(change) => set_open(app, &change.key, change.open),
            CollectionEvent::ContextMenu(request) => {
                app.ui.library_tree_menu = Some(request.key.clone());
                if request.key != app.ui.library_category {
                    app.ui.library_editor = false;
                    app.ui.library_category = request.key;
                }
            }
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => {
                app.ui.library_user.rename(&after.key, &after.name);
            }
            CollectionEvent::Delete(keys) => {
                let order: Vec<String> = rows.0.iter().map(|row| row.category.clone()).collect();
                for key in keys.into_iter().filter(|key| LibraryUserItems::is_user(key)) {
                    tree_actions::remove(app, &key, &order);
                }
            }
            _ => {}
        }
    }

    // Menu::context needs the request on every pass while the menu is open
    if let Some(request) = &out.menu {
        let order: Vec<String> = rows.0.iter().map(|row| row.category.clone()).collect();
        tree_actions::context_menu(app, ui, &out.response, &request.key, &order);
    }
}

/// The last filtered display order. Holding only a weak catalog identity lets replaced packages be released.
pub(crate) struct LibraryRows {
    catalog: std::sync::Weak<Vec<LibraryEntry>>,
    language: craft_i18n::Lang,
    search: String,
    category: String,
    favorites: Vec<String>,
    canvas: Option<LibraryCanvas>,
    show_missing: bool,
    types: LibraryTypes,
    rules: Option<Vec<FilterRule>>,
    order: Vec<usize>,
    at: HashMap<String, usize>,
}

fn visible(app: &mut MaterialCraftApp, entries: &Arc<Vec<LibraryEntry>>, target: &LibraryTarget) -> Arc<LibraryRows> {
    let language = crate::i18n::lang();
    let search = app.ui.library_search.trim();
    let category = if search.is_empty() { app.ui.library_category.as_str() } else { "" };
    let rules = app.ui.library_user.rules(category);
    let favorites: &[String] = if category == FAVORITES || rules.is_some() { &app.ui.library_favorites } else { &[] };
    let canvas = (!app.ui.library_show_other).then_some(target.canvas);
    let show_missing = app.ui.library_show_missing;
    let types = app.ui.library_types;

    if let Some(rows) = &app.library_rows
        && rows.catalog.as_ptr() == Arc::as_ptr(entries)
        && rows.language == language
        && rows.search == search
        && rows.category == category
        && rows.favorites == favorites
        && rows.canvas == canvas
        && rows.show_missing == show_missing
        && rows.types == types
        && rows.rules.as_deref() == rules
    {
        return Arc::clone(rows);
    }

    let translations = crate::i18n::host_i18n();
    let query = search.to_lowercase();
    let uses_favorites = rules.is_some_and(|rules| rules.iter().any(|rule| rule.scope == RuleScope::Favorites));
    let rule_values: Vec<_> = rules.into_iter().flatten().map(FilterRule::comparison_value).collect();

    let mut order: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            if (!show_missing && entry.missing.is_some())
                || canvas.is_some_and(|canvas| !matches!(entry.canvas, LibraryCanvas::Any | LibraryCanvas::View3d) && entry.canvas != canvas)
            {
                return false;
            }

            if !types.keeps(entry.canvas) {
                return false;
            }

            if !query.is_empty() {
                return translations.t(language, &entry.label).to_lowercase().contains(&query) || entry.id.to_lowercase().contains(&query);
            }

            if let Some(rules) = rules {
                let favorite = uses_favorites && favorites.contains(&entry.id);
                return rules.iter().zip(&rule_values).all(|(rule, value)| rule.passes_value(entry, favorite, value));
            }

            match category {
                "" => true,
                FAVORITES => favorites.contains(&entry.id),
                category if LibraryUserItems::is_user(category) => false,
                category => entry.category == category || entry.category.strip_prefix(category).is_some_and(|rest| rest.starts_with('/')),
            }
        })
        .map(|(index, _)| index)
        .collect();
    drop(rule_values);

    order.sort_by_cached_key(|&index| (translations.t(language, &entries[index].label).to_lowercase(), entries[index].id.as_str()));

    let at = order.iter().enumerate().map(|(row, &index)| (entries[index].id.clone(), row)).collect();
    let rows = Arc::new(LibraryRows {
        catalog: Arc::downgrade(entries),
        language,
        search: search.into(),
        category: category.into(),
        favorites: favorites.to_vec(),
        canvas,
        show_missing,
        types,
        rules: rules.map(<[FilterRule]>::to_vec),
        order,
        at,
    });

    app.library_rows = Some(Arc::clone(&rows));
    rows
}

/// The visible entries as the display order of a collection, keyed by entry id.
struct EntryRows<'a> {
    entries: &'a [LibraryEntry],
    rows: &'a LibraryRows,
}

impl<'a> EntryRows<'a> {
    /// The entry with id `id`.
    fn get(&self, id: &str) -> Option<&'a LibraryEntry> {
        self.rows.at.get(id).map(|at| &self.entries[self.rows.order[*at]])
    }
}

impl DisplayOrder<String> for EntryRows<'_> {
    fn len(&self) -> usize {
        self.rows.order.len()
    }

    fn key(&self, at: usize) -> String {
        self.entries[self.rows.order[at]].id.clone()
    }

    fn index_of(&self, key: &String) -> Option<usize> {
        self.rows.at.get(key).copied()
    }
}

impl ItemSource<String> for EntryRows<'_> {}

/// What dragging `entry` from the library carries for the library canvases, when the open graph takes it.
fn library_payload(target: &LibraryTarget, entry: &LibraryEntry) -> Option<LibraryDrag> {
    match &entry.item {
        LibraryItem::Operation { .. } | LibraryItem::FunctionInstance { .. } | LibraryItem::Pattern { .. } | LibraryItem::Environment { .. } => None,
        _ => target.takes(entry).then(|| LibraryDrag(entry.id.clone())),
    }
}

/// What dragging `entry` carries for the Function canvas, when the open graph takes it.
pub(crate) fn function_payload(target: &LibraryTarget, entry: &LibraryEntry) -> Option<FunctionLibraryDrag> {
    if !target.takes(entry) {
        return None;
    }

    match &entry.item {
        LibraryItem::Operation { operation } => Some(FunctionLibraryDrag::Operation(operation.clone())),
        LibraryItem::FunctionInstance { package, graph } => Some(FunctionLibraryDrag::Instance { package: package.clone(), graph: graph.clone() }),
        _ => None,
    }
}

/// The picture of an entry: its cooked thumbnail through the library's store.
struct Pictures<'a> {
    thumbs: &'a Thumbs,
    ctx: egui::Context,
    source: crate::thumbs::LibrarySource,
    request: ThumbRequest,
}

/// Paints one entry's thumbnail in the rect it is given.
type ThumbPainter = Box<dyn FnOnce(&ContentPainterCx, Rect)>;

impl Pictures<'_> {
    /// Request only visible entries. The caller can use a cooked picture or its stand-in.
    fn state(&self, entry: &LibraryEntry) -> Option<(Thumbnails<LibraryThumb>, TextureState)> {
        let key = match &entry.item {
            LibraryItem::Node { def } if entry.missing.is_none() && def != "dot" => LibraryThumb::Node(def.clone()),
            LibraryItem::Instance { package, graph } if entry.missing.is_none() => LibraryThumb::Graph { package: package.clone(), graph: graph.clone() },
            LibraryItem::Environment { file } => LibraryThumb::Environment(file.clone()),
            _ => return None,
        };
        let store = self.thumbs.library_thumbs(&self.ctx);
        let state = store.state(&self.ctx, &self.source, &key, &self.request, Priority::VISIBLE);
        Some((store, state))
    }

    fn of(&self, entry: &LibraryEntry) -> Option<ThumbPainter> {
        let (store, state) = self.state(entry)?;
        state.shown()?;
        Some(Box::new(move |cx, rect| {
            store.paint(cx, rect, &state, &ThumbPaint::default());
        }))
    }
}

/// The tooltip of an entry: its name, category and description, then why the open graph can't take it.
fn entry_tooltip(target: &LibraryTarget, entry: &LibraryEntry) -> String {
    let mut tip = format!("{}\n{}", entry.label, tr(&entry.category));
    if !entry.description.is_empty() {
        tip.push_str(&format!("\n\n{}", entry.description));
    }
    if let Some(reason) = target.refusal(entry).or_else(|| entry.warning.clone()) {
        tip.push_str(&format!("\n\n{reason}"));
    }
    tip
}

/// Tiles and list rows share hover, selection, double click and context menu actions.
fn entry_events<E>(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    out: craft_ui::contract::CollectionResponse<String, E>,
    rows: &EntryRows<'_>,
    target: &LibraryTarget,
) -> (Option<LibraryEntry>, Option<String>) {
    crate::toolbar::collection_cursor(&out);
    let mut add = None;
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(id) = keys.last() {
                    app.ui.library_selected = Some(id.clone());
                }
            }
            CollectionEvent::ContextMenu(request) => app.ui.library_selected = Some(request.key),
            CollectionEvent::Activate(id) => add = rows.get(&id).filter(|entry| target.takes(entry)).map(|entry| (*entry).clone()),
            _ => {}
        }
    }

    let menu_key = out.menu.as_ref().map(|request| request.key.as_str());
    let (picked, favorite) = entry_menu(app, ui, &out.response, menu_key, rows, target);
    (add.or(picked), favorite)
}

/// The context menu of the entry the collection's request names: add it to the graph, or change its star. Both run after the pass.
fn entry_menu(
    app: &MaterialCraftApp,
    ui: &mut Ui,
    opener: &Response,
    key: Option<&str>,
    rows: &EntryRows<'_>,
    target: &LibraryTarget,
) -> (Option<LibraryEntry>, Option<String>) {
    let Some(entry) = key.and_then(|id| rows.get(id)) else { return (None, None) };

    let takes = target.takes(entry);
    let label = if app.ui.library_favorites.contains(&entry.id) { tr("Remove From Favorites") } else { tr("Add To Favorites") };
    let (mut add, mut favorite) = (None, None);

    let _ = Menu::context(tr("Library entry"), opener).show(ui, |ui, _| {
        if MenuItem::new(tr("Add to graph")).enabled(takes).show(ui).ran {
            add = Some(entry.clone());
        }
        if MenuItem::new(label).icon(IconSpec::svg(IconId::new("mc-star"))).show(ui).ran {
            favorite = Some(entry.id.clone());
        }

        Divider::horizontal().show(ui);
        let extension = RuleField::Extension.of(entry);
        let facts = [("Name", entry.label.as_str()), ("Url", entry.id.as_str()), ("Category", entry.category.as_str()), ("Extension", extension)];
        for (field, value) in facts.into_iter().filter(|(_, value)| !value.is_empty()) {
            let _ = MenuItem::heading(tr(field)).detail(value.to_string()).show(ui);
        }
    });

    (add, favorite)
}

/// Draw matching entries and dispatch compatible additions or favorite changes.
fn items(app: &mut MaterialCraftApp, ui: &mut Ui, entries: &Arc<Vec<LibraryEntry>>, target: &Arc<LibraryTarget>) {
    let order = visible(app, entries, target);
    let rows = EntryRows { entries, rows: &order };
    let empty = match app.ui.library_category.as_str() {
        FAVORITES if app.ui.library_search.trim().is_empty() => tr("Select an entry and click the star to add it to Favorites"),
        category if app.ui.library_search.trim().is_empty() && app.ui.library_user.get(category).is_some_and(|item| !item.is_filter()) => {
            tr("Add a filter to this folder to show entries here")
        }
        category if app.ui.library_search.trim().is_empty() && !category.is_empty() => tr("Nothing in this category yet"),
        _ => tr("Nothing matches"),
    };

    let (icons, labels) = (app.ui.prefs.library_icons, app.ui.prefs.library_labels);
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let cx = StyleCx::of_env(&ctx, &env);
    let size = picture_size(icons, labels, cx.tokens.size.thumb.lg);
    let (nodes, categories) = (NodePalette::from_style(&cx), cx.token_group::<CategoryColors>());
    let graphite = crate::appearance::is_graphite(&env);

    // Request the displayed height even when a label widens the cell
    let picture_side = if app.ui.prefs.library_list { LIST_ROW } else { size.y };
    let request = ThumbRequest::for_cell(picture_side, ctx.pixels_per_point());
    let pictures = Pictures { thumbs: &app.thumbs, ctx: ctx.clone(), source: app.thumbs.library_source(&app.session.library), request };
    let current = app.ui.library_selected.as_ref().filter(|id| rows.index_of(id).is_some());
    let selection = current.map_or_else(Selection::default, |id| Selection::single(id.clone()));
    let hue = |entry: &LibraryEntry| match &entry.item {
        LibraryItem::Node { def } if entry.missing.is_none() => nodes.tone(NodeType::Material(def)),
        _ => categories.of(&entry.category),
    };

    let (for_canvas, for_function) = (entries.clone(), entries.clone());
    let (canvas_target, function_target) = (target.clone(), target.clone());
    let library_drag =
        move |drag: &ListDrag<String>| for_canvas.iter().find(|entry| entry.id == drag.grabbed).and_then(|entry| library_payload(&canvas_target, entry));
    let function_drag =
        move |drag: &ListDrag<String>| for_function.iter().find(|entry| entry.id == drag.grabbed).and_then(|entry| function_payload(&function_target, entry));
    let environment_drag = |drag: &ListDrag<String>| {
        let (_, file) = materialcraft_engine::geom::view::environment_asset(drag.grabbed.strip_prefix("environment:")?)?;
        Some(crate::view3d::EnvironmentDrag(file))
    };
    let favorites = &app.ui.library_favorites;
    let keyboard = graphite && crate::docking::title_controls::keyboard_navigation(&ctx);
    let mut focus = Rect::NOTHING;

    let (add, favorite) = if app.ui.prefs.library_list {
        let out = List::<String>::new(tr("Library entries"))
            .select(SelectMode::Single)
            .selection(Bind::given(selection))
            .activate(ActivateOn::DoubleClick)
            .empty(empty)
            .drag_payload(library_drag)
            .drag_payload(function_drag)
            .drag_payload(environment_drag)
            .show_items(ui, &rows, &mut |id, _| {
                let Some(entry) = rows.get(id) else { return ListRow::new("") };
                let mut row = ListRow::new(entry.label.clone()).tooltip(entry_tooltip(target, entry));
                let picture = pictures.of(entry);
                if graphite {
                    let icon = entry_icon(entry);
                    let dimmed = !target.takes(entry);
                    row = asset_row(row, move |cx, rect| {
                        match picture {
                            Some(paint) => paint(cx, rect),
                            None => library_tile_face::glyph(cx, rect, icon),
                        }
                        if dimmed {
                            library_tile_face::dim_picture(cx, rect);
                        }
                    });
                } else {
                    let size = ThumbSize::Custom(ThumbPoints::new(LIST_ROW as u16));
                    row = row.stripe(DataColor::new(rgba_color(hue(entry))), StrokeWidth::Medium);
                    row = match picture {
                        Some(paint) => row.thumb(size, paint),
                        None => row.icon(IconSpec::svg(entry_icon(entry))),
                    };
                    if !target.takes(entry) {
                        row = row.ink(RowInk::Muted);
                    }
                }

                // Warnings take precedence over the favorite star
                if favorites.contains(&entry.id) {
                    row = row.trailing_icon(IconId::new("mc-star"), tr("Favorite"));
                }

                if let Some(warning) = &entry.warning {
                    row = row.trailing_icon(IconId::new("mc-warning"), warning.clone()).trailing_tone(Tone::Warn);
                }
                row
            });

        entry_events(app, ui, out, &rows, target)
    } else {
        let compact = names_beside(icons);
        let lines = if icons == LibraryIcons::Small { 2 } else { 1 };
        let caption = ui.scope_id().with("library-asset-caption");
        let out = tile_grid(&env, icons, labels, size)
            .select(SelectMode::Single)
            .selection(Bind::given(selection))
            .empty(empty)
            .drag_payload(library_drag)
            .drag_payload(function_drag)
            .drag_payload(environment_drag)
            .show_items(ui, &rows, &mut |id, item| {
                let Some(entry) = rows.get(id) else { return Tile::new("") };
                if keyboard && item.row.lead {
                    focus = item.rect;
                }
                let tint = (!graphite).then(|| DataColor::new(rgba_color(hue(entry))));
                let tile = match tint {
                    Some(color) => Tile::new(entry.label.clone()).hue(color),
                    None => asset_tile(entry.label.clone()),
                }
                .tooltip(entry_tooltip(target, entry));
                let dimmed = !target.takes(entry);
                let mut tile = if labels && compact {
                    // Small and Tiny draw their own captions beside the picture. Follow the
                    // selection fill when the theme switches to a different foreground ink.
                    let selection = if graphite && env.tokens.color.text.normal != env.tokens.color.text.on_selected {
                        motion::fade(&ctx, &env, caption.with(id), item.row.selected, motion::Trigger::State)
                    } else {
                        f32::from(u8::from(item.row.selected))
                    };
                    let face = library_tile_face::LibraryTileFace { name: entry.label.clone(), lines, hue: tint, icon: entry_icon(entry), dimmed, selection };
                    let picture = pictures.of(entry);
                    tile.plateless().thumb(ThumbAspect::of_size(size.x, size.y), move |cx, rect| library_tile_face::paint(cx, rect, &face, picture))
                } else if graphite {
                    let texture = pictures.state(entry).and_then(|(_, state)| state.shown());
                    let icon = entry_icon(entry);
                    tile.thumb(ThumbAspect::SQUARE, move |cx, rect| library_tile_face::square(cx, rect, texture, icon, compact, dimmed))
                } else {
                    match pictures.of(entry) {
                        Some(paint) => tile.thumb(ThumbAspect::SQUARE, paint),
                        None => tile.icon(entry_icon(entry)),
                    }
                };

                if dimmed && !graphite {
                    tile = tile.dimmed();
                }

                if favorites.contains(&entry.id) {
                    tile = tile.badge(TileBadge::new(BadgeSlot::EndTop, BadgeKind::Glyph(IconId::new("mc-star")), Tone::Neutral, Some(tr("Favorite").into())));
                }

                if entry.missing.is_some() {
                    tile = tile.badge(TileBadge::new(
                        BadgeSlot::EndTop,
                        BadgeKind::Glyph(IconId::new("clock")),
                        Tone::Neutral,
                        Some(tr("Not in MaterialCraft yet").into()),
                    ));
                }

                match &entry.warning {
                    Some(warning) => tile.status(TileStatus::Offline(Some(warning.clone().into()))),
                    None => tile,
                }
            });

        let opener = &out.response.response;
        // The grid itself receives the kit's focus ring. Indicate the item Enter will activate.
        if focus.is_positive() && opener.has_focus() {
            let stroke = egui::Stroke::new(env.tokens.stroke.focus, rgba_color(env.tokens.color.text.normal));
            ui.painter().with_clip_rect(opener.rect).rect_stroke(
                focus,
                if compact { 0.0 } else { env.tokens.shape.radius.control },
                stroke,
                egui::StrokeKind::Inside,
            );
        }

        entry_events(app, ui, out.response, &rows, target)
    };

    if let Some(id) = favorite {
        toggle_favorite(app, &id);
    }

    if let Some(entry) = add {
        add_entry(app, &entry);
    }
}

/// The height of a row of the list view, as the reference's.
pub(crate) const LIST_ROW: f32 = 26.0;

/// Insert a shared graph item in the active editor and update its own selection.
pub(crate) fn add_graph_item(app: &mut MaterialCraftApp, entry: &LibraryEntry, at: [f32; 2]) {
    let target = crate::annotation::target(app);
    crate::annotation::activate(app, target);
    if let Some(result) = app.run("library.add", serde_json::json!({"entry": entry.id, "at": at, "snapToGrid": app.ui.prefs.snap_to_grid})) {
        let id = result["result"]["id"].as_u64().and_then(|id| u32::try_from(id).ok());
        let selection = if app.session.annotation_selection.is_some() { Vec::new() } else { id.into_iter().collect() };
        if let Some(editor) = &mut app.function_editor {
            if editor.target == crate::function::FunctionTarget::Graph {
                app.session.selection = selection.iter().map(|&id| materialcraft_engine::core::NodeId(u64::from(id))).collect();
            }
            editor.selection = selection.clone();
            editor.selected_wires = craft_behavior::Selection::default();
        }
        if let Some(editor) = &mut app.pattern_editor {
            editor.selection = selection;
            editor.selected_wires = craft_behavior::Selection::default();
        }
    }
}

/// Add `entry` to the open graph: native nodes next to the selection, the rest in the view
pub(crate) fn add_entry(app: &mut MaterialCraftApp, entry: &LibraryEntry) {
    if entry.canvas == LibraryCanvas::Any {
        let camera = crate::annotation::camera(app);
        add_graph_item(app, entry, [camera.center.x as f32, camera.center.y as f32]);
        return;
    }

    match &entry.item {
        LibraryItem::Environment { file } => {
            app.run("view.3d", serde_json::json!({"environment": file}));
        }
        LibraryItem::Operation { operation } => crate::function::library::add(app, &FunctionLibraryDrag::Operation(operation.clone())),
        LibraryItem::FunctionInstance { package, graph } => {
            crate::function::library::add(app, &FunctionLibraryDrag::Instance { package: package.clone(), graph: graph.clone() })
        }
        LibraryItem::Pattern { kind } => crate::pattern::library::add(app, *kind),
        LibraryItem::Node { def } => crate::graph::add_node_near_selection(app, def),
        _ => crate::graph::add_entry_in_view(app, &entry.id),
    }
}

#[cfg(test)]
#[path = "library.test.rs"]
mod tests;
