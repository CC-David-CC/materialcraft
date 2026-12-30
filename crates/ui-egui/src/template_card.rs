//! Starter materials on Home use the same tile faces and thumbnails as New Graph.
use std::borrow::Cow;

use craft_behavior::keyed;
use craft_ui::contract::{ActivateOn, CollectionEvent, Props as _, SelectMode, ShowCollection as _, Sizing};
use craft_ui::list::ThumbAspect;
use craft_ui::runtime::env::Env;
use craft_ui::style::UiTokens;
use craft_ui::tile_grid::{CaptionType, ColumnRule, PictureEdge, TileGrid};
use egui::Ui;
pub(crate) use materialcraft_engine::samples::Starter as TemplateCard;
use materialcraft_engine::samples::starter;

use crate::{i18n::tr, library, thumbs::Thumbs};

pub(crate) fn cards() -> impl IntoIterator<Item = &'static TemplateCard> {
    ["layered", "layered_direction", "layered_coat", "layered_scatter"].into_iter().filter_map(starter)
}

pub(crate) fn show(ui: &mut Ui, thumbs: &Thumbs) -> Option<String> {
    let cards: Vec<_> = cards().into_iter().collect();
    let source = keyed(&cards, |card| card.id).with_text(|card| Cow::Borrowed(tr(card.label)));
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let painter = ui.painter().clone();

    // Keep four starters in one row until their captions would be narrower than Library tiles
    let columns = if ui.available_width() < cards.len() as f32 * library::large_tile(ui).x { 2 } else { cards.len() };
    let grid = TileGrid::new(tr("Templates"))
        .select(SelectMode::Single)
        .activate(ActivateOn::Click)
        .column_rule(ColumnRule::Exactly(columns))
        .picture_edge(PictureEdge::Fill)
        .caption_type(CaptionType::Body)
        .detail_line()
        .sizing(Sizing::FillWidth)
        .natural_height(true);
    let result = library::asset_feedback(ui, |ui| {
        grid.show_items(ui, &source, &mut |_, item| {
            let Some(&card) = cards.get(item.at) else { return library::asset_tile(String::new()) };
            painter.rect_filled(item.rect, UiTokens::corner(tokens.shape.radius.control), library::template_fill(&tokens.color));
            library::asset_tile(tr(card.label).to_owned()).detail(tr(card.section)).description(tr(card.description)).tooltip(tr(card.description)).thumb(
                ThumbAspect::SQUARE,
                move |cx, rect| {
                    thumbs.paint_template(cx, rect, card.id);
                },
            )
        })
    });
    crate::toolbar::collection_cursor(&result.response);
    result.response.events.into_iter().find_map(|event| match event {
        CollectionEvent::Activate(id) => Some(id.to_owned()),
        _ => None,
    })
}
