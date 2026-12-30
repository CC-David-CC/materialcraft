use crate::MaterialCraftApp;
use craft_ui::testing::access::{AccessTree, tree_of};
use egui::{Pos2, Rect, vec2};
use materialcraft_engine::core::NodeId;

/// The whole app in an offscreen egui context, driven one frame at a time
pub(super) struct Frames {
    pub(super) ctx: egui::Context,
    pub(super) app: MaterialCraftApp,
    pub(super) time: f64,
    pub(super) canvas_text: Vec<String>,
    /// Each text painted over the canvas last frame, with its rect on screen and its ink.
    pub(super) canvas_runs: Vec<(String, Rect, egui::Color32, egui::FontFamily)>,
    pub(super) access: Option<AccessTree>,
    /// The bounds of each textured shape (an icon or a picture) painted last frame, in every layer.
    pub(super) textured: Vec<Rect>,
    /// The window's size in points.
    pub(super) size: egui::Vec2,
}

impl Frames {
    /// `session` after a few frames, so the canvas is laid out
    pub(super) fn new(session: materialcraft_engine::Session) -> Frames {
        let ctx = egui::Context::default();
        // The passes' access trees are read by `rect_of`; a context makes none unless asked
        ctx.enable_accesskit();
        let mut app = MaterialCraftApp::headless(session, crate::UiState::default());
        // Keep the Library in the layout without cooking unrelated material previews.
        app.ui.library_category = "Graph items".into();
        let mut f =
            Frames { ctx, app, time: 0.0, canvas_text: Vec::new(), canvas_runs: Vec::new(), access: None, textured: Vec::new(), size: vec2(1600.0, 960.0) };
        MaterialCraftApp::install_headless_runtime(&f.ctx, None).expect("runtime");
        f.logic();
        for _ in 0..3 {
            f.run(Vec::new(), egui::Modifiers::NONE);
        }
        f
    }

    /// eframe's per-frame start, which reads none of the frame's input: the input hook hands the app what the last
    /// frame fired, and `logic` runs it before the frame draws.
    fn logic(&mut self) {
        eframe::App::raw_input_hook(&mut self.app, &self.ctx, &mut egui::RawInput::default());
        self.app.step(&self.ctx);
    }

    /// Draw a desktop-sized frame with synthetic input, then start the next frame as eframe does, so the commands
    /// the input fired have run when this returns
    pub(super) fn run(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        self.draw_frame(events, modifiers);
    }

    pub(super) fn draw_frame(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<egui::epaint::ClippedShape> {
        self.time += 0.05;
        let events = std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect();
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, self.size));
        let input = egui::RawInput { events, screen_rect, time: Some(self.time), ..Default::default() };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.draw(ui));
        self.logic();
        self.access = Some(tree_of(&mut output));
        let canvas_shapes: Vec<_> = output
            .shapes
            .iter()
            .filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if self.app.graph.view.contains(text.pos)))
            .map(|shape| shape.shape.clone())
            .collect();
        self.canvas_text = craft_ui::testing::text::painted(&canvas_shapes);
        self.canvas_runs = canvas_shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => {
                    let format = &text.galley.job.sections.first()?.format;
                    let ink = if format.color == egui::Color32::PLACEHOLDER { text.fallback_color } else { format.color };
                    (ink.a() != 0)
                        .then(|| (text.galley.text().to_owned(), Rect::from_min_size(text.pos, text.galley.size()), ink, format.font_id.family.clone()))
                }
                _ => None,
            })
            .collect();
        self.textured = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
                egui::Shape::Rect(rect) if shape.shape.texture_id() != egui::TextureId::default() => Some(rect.rect),
                _ => None,
            })
            .collect();

        // These interaction tests inspect shapes without uploading textures
        output.textures_delta.clear();
        output.shapes
    }

    /// Whether the inspected-node indicator is painted inside the given node's card
    pub(super) fn paints_inspected_marker(&mut self, node: NodeId) -> bool {
        let shapes = self.draw_frame(Vec::new(), egui::Modifiers::NONE);
        let tokens = crate::theme::Tokens::get(&self.ctx);
        let (_, rect) = self.app.graph.rects.iter().find(|(id, _)| *id == node).unwrap();

        shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Circle(circle)
            if rect.contains(circle.center) && circle.fill == tokens.accent && circle.stroke.color == tokens.text_strong)
        })
    }

    pub(super) fn paints_hover_outline(&mut self, card: Rect) -> bool {
        self.draw_frame(Vec::new(), egui::Modifiers::NONE).iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(r) if r.stroke.color == egui::Color32::WHITE
                && r.rect.expand(2.0).contains_rect(card) && card.expand(2.0).contains_rect(r.rect)
                && shape.clip_rect.intersects(r.rect))
        })
    }

    /// Looks for the theme's node colour in the actual paint output for one control or card.
    pub(super) fn paints_node_tone(&mut self, bounds: Rect, node: super::NodeType<'_>) -> bool {
        let env = craft_ui::runtime::env::Env::of_root(&self.ctx);
        let cx = craft_ui::style::StyleCx::of_env(&self.ctx, &env);
        let tone = craft_ui::style::rgba_color(super::NodePalette::from_style(&cx).tone(node));
        let shapes = self.draw_frame(Vec::new(), egui::Modifiers::NONE);
        shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Rect(fill) => bounds.expand(1.0).contains_rect(fill.rect) && shape.clip_rect.intersects(fill.rect) && fill.fill == tone,
            _ => false,
        })
    }

    /// Verifies the glyph, ink and coloured square together. The expected icon uses the active icon pack and atlas.
    pub(super) fn assert_node_badge(&mut self, bounds: Rect, node: super::NodeType<'_>, glyph: &'static str) {
        use craft_ui::primitives::{IconSpec, paint_icon};
        use craft_ui::style::{StyleCx, rgba_color};

        let shapes = self.draw_frame(Vec::new(), egui::Modifiers::NONE);
        let env = craft_ui::runtime::env::Env::of_root(&self.ctx);
        let cx = StyleCx::of_env(&self.ctx, &env);
        let palette = super::NodePalette::from_style(&cx);
        let tone = palette.tone(node);
        let ink = rgba_color(palette.swatch_ink(tone, &cx));
        let square = shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(fill)
                    if bounds.expand(1.0).contains_rect(fill.rect)
                        && shape.clip_rect.intersects(fill.rect)
                        && fill.fill == rgba_color(tone)
                        && (fill.rect.width() - fill.rect.height()).abs() <= 1.0 =>
                {
                    Some(fill.rect)
                }
                _ => None,
            })
            .expect("the node has a coloured square");

        // Rasterisation keys include size, so draw the reference glyph at this tile's scale
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("expected node icon"));
        let icon = IconSpec::svg(craft_behavior::IconId::new(glyph)).data_color(ink.into());
        paint_icon(&self.ctx.layer_painter(layer), &env.tokens, cx.direction, square, &icon);
        let expected = self.ctx.graphics_mut(|layers| std::mem::take(layers.entry(layer)));
        for shape in expected.all_entries() {
            let egui::Shape::Mesh(reference) = &shape.shape else { continue };
            let found = shapes.iter().any(|shape| {
                let egui::Shape::Mesh(mesh) = &shape.shape else { return false };
                square.expand(1.0).contains_rect(mesh.calc_bounds())
                    && shape.clip_rect.intersects(mesh.calc_bounds())
                    && mesh.texture_id == reference.texture_id
                    && mesh.vertices.iter().map(|v| (v.uv, v.color)).eq(reference.vertices.iter().map(|v| (v.uv, v.color)))
            });
            assert!(found, "the {glyph} glyph should be painted in its contrast ink inside {square:?}");
        }

        assert!(expected.all_entries().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(_))), "the icon set draws {glyph}");
    }

    /// The bounds of a named control with `role` in the last frame.
    pub(super) fn rect_of(&self, role: egui::accesskit::Role, name: &str) -> Rect {
        self.access
            .as_ref()
            .into_iter()
            .flat_map(AccessTree::keys)
            .find(|key| {
                self.access
                    .as_ref()
                    .is_some_and(|tree| tree.role_of(*key) == Some(craft_ui::runtime::access::Role::Node(role)) && tree.name_of(*key) == Some(name))
            })
            .and_then(|key| self.access.as_ref().and_then(|tree| tree.bounds_of(key)))
            .unwrap_or_else(|| panic!("missing {role:?} control {name}"))
    }

    /// The midpoint of a published wire curve.
    pub(super) fn wire_midpoint(curve: &[Pos2; 4]) -> Pos2 {
        let p = (curve[0].to_vec2() + 3.0 * curve[1].to_vec2() + 3.0 * curve[2].to_vec2() + curve[3].to_vec2()) / 8.0;
        Pos2::new(p.x, p.y)
    }

    /// Press and release the primary button at `pos`, a second after any earlier click so the two never pair into a double-click
    pub(super) fn click(&mut self, pos: Pos2, modifiers: egui::Modifiers) {
        self.time += 1.0;
        self.run(vec![egui::Event::PointerMoved(pos)], modifiers);
        for pressed in [true, false] {
            self.run(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }], modifiers);
        }
    }

    /// The center of node `id` on screen last frame
    pub(super) fn center(&self, id: NodeId) -> Pos2 {
        self.app.graph.rects.iter().find(|(n, _)| *n == id).map(|(_, r)| r.center()).unwrap_or_else(|| panic!("node {id:?} is not on screen"))
    }

    /// The node the 2D view shows once the graph has cooked
    pub(super) fn shown(&mut self) -> Option<NodeId> {
        self.app.session.cook();
        self.app.session.view2d_image().map(|(id, _)| id)
    }
}
