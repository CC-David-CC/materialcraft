//! The image area of the 2D view: the shown image on a canvas that pans and zooms, the tile edge, the UV layout, the
//! color sampler and the size line

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, CursorIcon, CursorPriority, PaintedCursor, PixelSize, PressPhase};
use craft_ui::canvas::{
    AppPaint, Canvas, CanvasTool, Extent, NavigationOptions, RasterDisplay, ToolAction, ToolContext, ToolHost, ToolHostResponse, ToolPath, ToolPointer,
    ViewTarget, WheelScheme, canvas_space, tool_pass, with_canvas_space,
};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{Checker, ContentPainterCx, DocRun, Draw, Revision};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::pointer::hover_point_in;
use craft_ui::style::{DataColor, StyleCx, rgba_color};
use egui::{Align, Align2, Color32, Layout, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use materialcraft_engine::View2d;
use materialcraft_engine::image::Image;
use serde_json::json;

use super::image_source::{Backdrop, ImageSource, MIX_ONE};
use super::shown::Shown;
use super::shown_image::ShownImage;
use crate::MaterialCraftApp;
use crate::data_colors::{ViewportInk, pasteboard};
use crate::i18n::tr;
use crate::state::ImageCamera;

/// Side of one checkerboard square on screen
const CHECKER_SIDE: f32 = 8.0;
const CHECKER_LIGHT: Color32 = Color32::from_gray(0x9a);
const CHECKER_DARK: Color32 = Color32::from_gray(0x66);
/// Radius of the ring that marks the color sampler
const SAMPLER_RADIUS: f32 = 5.0;
/// The largest background image file that is read
#[cfg(not(target_arch = "wasm32"))]
const MAX_BACKGROUND_BYTES: u64 = 256 << 20;
/// How far the physical size may stretch the image, so a degenerate size keeps it visible
const MAX_PHYSICAL_STRETCH: f32 = 100.0;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: Option<&Shown>) {
    // Drop a background that was removed or replaced even when no image or only one channel shows
    if app.view2d.background.as_ref().is_some_and(|(path, _)| app.session.view2d.background.as_ref() != Some(path)) {
        app.view2d.background = None;
    }

    let Some(shown) = shown else {
        app.view2d.viewport = Rect::NOTHING;
        empty(app, ui);
        return;
    };

    let size = shown.size;
    let document = Size::new(f64::from(size[0]), f64::from(size[1]));
    let settings = app.session.view2d.clone();
    let graph = super::pinned_image::graph(app);
    let parent = graph.get(&app.session).ok().map(|g| (graph.document, graph.graph, g.parent_size_px()));
    let parent_changed = app
        .view2d
        .parent_size
        .zip(parent)
        .is_some_and(|((doc, graph, previous), (current_doc, current_graph, current))| doc == current_doc && graph == current_graph && previous != current);
    let mut camera = zoom_lock(app, size, parent_changed);
    let all_channels = !shown.image.is_gray() && settings.channel == "rgba";
    let original_size = shown.image.size();

    let background = if settings.channel == "rgba" { background(app) } else { None };
    let share = background_share(&settings);
    let mixing = background.is_some() && share > 0;
    let revision = revision(shown, &settings, app.view2d.background_generation);
    let pixels = display_source(app, shown, revision);
    let premultiplied = app.view2d.shown_premultiplied;

    // Stretch the source texture to avoid uploading duplicate texels
    let compact = pixels.is_some()
        && app.view2d.viewport_side.is_some_and(|screen| original_size[0].max(original_size[1]) < screen && size[0].max(size[1]) > screen)
        && (0..2).all(|axis| size[axis].is_multiple_of(original_size[axis]))
        && !mixing;
    let raster_size = if compact { original_size } else { size };
    let backdrop = if all_channels && !settings.checkerboard { Backdrop::Black } else { Backdrop::Clear };
    let edges = settings.uv.then(|| super::uv_overlay::edges(app));
    let host_source = pixels.as_deref().map(|pixels| {
        ImageSource::new(original_size, pixels, premultiplied, backdrop, revision).resized(raster_size).mixed_with(app.view2d.shown_background.as_ref())
    });
    let sampler_mark = settings.sampler.filter(|_| settings.information);

    let ppp = ui.ctx().pixels_per_point();

    // Fit unplaced views before input while preserving manual zoom and centre
    let area = if camera.fit { Rect::ZERO } else { Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)) };
    let given = camera.view(area).aspect(f64::from(physical_stretch(app, size)));

    // The fitted image fills the view edge to edge, as in production
    let target = ViewTarget::new(document).fit_margin(0.0).fit_ceiling(super::ZOOM_SCHEME.with_hundred(f64::from(ppp)).max_device());
    let mut navigation = NavigationOptions::default();
    navigation.wheel = WheelScheme::Zoom;
    navigation.invert_wheel_zoom = app.ui.prefs.invert_zoom;

    // Stop panning when the pointer stops
    navigation.flick_panning = false;

    // Allow panning beyond the image even when fitted
    navigation.overscroll = true;
    let sampling = settings.information && !app.view2d.sampler_paused;
    let mut sampler = SamplerTool { size, tiled: settings.tiled, picked: None };
    app.view2d.hand.options = navigation;

    #[cfg(not(target_arch = "wasm32"))]
    let mut device = device_picture(ui.ctx(), app.view2d.gpu.as_mut(), shown, &settings, all_channels, background.as_deref());
    #[cfg(target_arch = "wasm32")]
    let mut device: Option<()> = None;
    let hand = &mut app.view2d.hand;
    let mut hosted: Option<ToolHostResponse> = None;

    let canvas = Canvas::new(tr("2D view")).document(target).navigation(navigation).pasteboard(pasteboard(ui)).view(Bind::given(given)).show(ui, |ui, body| {
        // Skip tool input on measuring passes to avoid handling gestures twice
        let pass = tool_pass(&body.env);
        let measuring = pass.is_none();
        if let Some(pass) = pass {
            let tool: &mut dyn CanvasTool = if sampling { &mut sampler } else { &mut *hand };
            hosted = Some(ToolHost::new().run(ui, &pass, tool));
        }

        // A repeating quad avoids RasterDisplay's limit of 31 copies per axis
        let wrapped = host_source.is_none() && settings.tiled;
        let display = match &host_source {
            Some(source) => RasterDisplay::new(tr("Image"), source),
            None if wrapped => device_tiled_display(&mut device, size, ppp, measuring, all_channels && settings.checkerboard),
            None => device_display(&mut device, size, ppp, measuring),
        };

        let mut display = display.picture();
        if all_channels && settings.checkerboard && !wrapped {
            display = display.checkerboard(checker());
        }

        if settings.tiled && !wrapped {
            display = display.extent(Extent::Tiled).uncapped(true);
        }

        if raster_size == size {
            display.show_at(ui, body.rect);
        } else if let Some(mut space) = canvas_space(&body.env) {
            let [sx, sy]: [f64; 2] = std::array::from_fn(|axis| f64::from(size[axis]) / f64::from(raster_size[axis]));
            space.view.center.x /= sx;
            space.view.center.y /= sy;
            space.view.zoom *= sy;
            space.view.aspect *= sx / sy;
            with_canvas_space(ui, space, |ui| display.show_at(ui, body.rect));
        }

        let paint =
            AppPaint::new(|painter, view: CanvasView| paint_overlays(painter, &view, size, settings.tiled, edges.as_deref().map(Vec::as_slice), sampler_mark));
        RasterDisplay::painted(Label::Empty, PixelSize::new(size[0], size[1]), paint).id_salt("overlays").show_at(ui, body.rect);
    });

    let output = canvas.output;
    let area = output.view.map_or(output.response.rect, |view| view.rect);

    if !area.is_positive() || !craft_ui::runtime::measure::effect(ui.ctx(), "2D viewport placement") {
        return;
    }

    app.view2d.viewport = area;
    app.view2d.image_size = Some(size);
    app.view2d.parent_size = parent;
    let hosted = hosted.unwrap_or_default();

    // Keep the arrow over the inspected pixel until a pan begins
    if app.view2d.sampler_paused && matches!(output.press.phase, PressPhase::Hover) && hosted.cursor == Some(PaintedCursor::Hand.into()) {
        craft_ui::runtime::cursor::request(ui.ctx(), CursorIcon::Default.into(), CursorPriority::Tool);
    }

    // Both tool panning and canvas navigation end the fit
    let moved = output.navigated || hosted.pan.is_some();

    // Prefer canvas navigation unless the tool moved the view
    let next = if output.navigated && hosted.pan.is_none() { output.view.or(hosted.view) } else { hosted.view.or(output.view) }.unwrap_or(given);
    camera = ImageCamera::from_view(&next, camera.fit && !moved);
    app.ui.image_camera = camera;
    app.view2d.viewport_side = Some((area.width().max(area.height()) * ppp).ceil() as u32);

    // Keep the last sampled pixel in the readout after the drag ends
    if let Some(fraction) = sampler.picked {
        app.run("view.2d", json!({"sampler": fraction}));
    }

    // Track the image on screen even when the hand tool moves it under a stationary pointer
    if settings.information
        && output.response.contains_pointer()
        && let Some(space) = output.space
        && let Some(pointer) = hover_point_in(ui.ctx(), space.view.rect)
        && let Some(fraction) = fraction_under(pointer, tile(&space.view, size), settings.tiled)
    {
        let position = super::pixel_readout::PixelReadout::position(size, fraction);

        if app.view2d.hover != Some(position) {
            app.view2d.hover = Some(position);

            // The Information dock may paint first or live in another window
            ui.ctx().request_repaint_of(app.view2d.information_viewport);
        }
    }

    size_line(ui, output.response.rect, shown, settings.information, crate::cook::held_preview_status(app));
}

/// The view with no image: the dark surround and the hint, and nothing kept of the last image
fn empty(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let text = tr("Double-click a node to show it here");
    let given = CanvasView::new(ui.available_rect_before_wrap(), Point::ZERO, 1.0);
    Canvas::new(tr("2D view")).pasteboard(pasteboard(ui)).view(Bind::given(given)).show(ui, |ui, body| {
        let paint = AppPaint::new(|painter, view: CanvasView| {
            let ink = ViewportInk::of(&painter.style_cx());
            let style = painter.style_cx().tokens.typography.get(craft_theme::TypeRole::Body);
            crate::view_lettering::write(painter, &ink, view.rect.center(), Align2::CENTER_CENTER, text, style, false);
        });
        RasterDisplay::painted(Label::Empty, PixelSize::new(1, 1), paint).show_at(ui, body.rect);
    });

    if craft_ui::runtime::measure::effect(ui.ctx(), "view2d release") {
        release(app);
    }
}

/// A hidden dock skips both `show` and `empty`. Keep its frame available for copy
/// while the source is still valid, including a pin in a background document.
pub(super) fn release_stale_hidden(app: &mut MaterialCraftApp, command: &str) {
    if (app.view2d.shown.is_none() && app.view2d.device_shown.is_none()) || app.ui.dock.is_shown(crate::docking::Panel::View2d) {
        return;
    }

    // An unrelated graph can reuse both the node ID and the cooked content key
    let graph = super::pinned_image::graph(app);
    let replaced = command == "file.reload" && graph.document == app.session.document_id;
    let same_graph = app.view2d.parent_size.is_some_and(|(document, index, _)| document == graph.document && (index == graph.graph || super::is_pinned(app)));
    if !replaced
        && same_graph
        && Shown::current(app).is_some_and(|shown| app.view2d.shown_revision == Some(revision(&shown, &app.session.view2d, app.view2d.background_generation)))
    {
        return;
    }

    app.view2d.viewport = Rect::NOTHING;
    release(app);
}

/// Drops what the view kept of the last image: the screenshot buffer must not outlive its image.
fn release(app: &mut MaterialCraftApp) {
    let state = &mut app.view2d;
    state.shown = None;
    state.device_shown = None;
    state.probe.clear();
    state.readouts = [None; 2];
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(gpu) = &mut state.gpu {
        gpu.release();
    }

    state.shown_premultiplied = false;
    state.shown_background = None;
    state.shown_revision = None;
    state.source_revision = None;
    state.provisional_size = None;
    state.histogram = None;
    state.image_size = None;
    state.parent_size = None;
    state.viewport_side = None;
    state.hover = None;
}

/// The saved camera after the zoom lock's rule for a new image size: without the lock a manual zoom keeps the image as
/// large on screen as the last one. The same size as last pass (a second pass of the frame among them) changes nothing.
fn zoom_lock(app: &MaterialCraftApp, size: [u32; 2], parent_changed: bool) -> ImageCamera {
    let image = Size::new(f64::from(size[0]), f64::from(size[1]));
    let mut camera = app.ui.image_camera.sanitized_for(image);
    let Some(previous) = app.view2d.image_size else { return camera };
    if previous == size || (camera.fit && !(parent_changed && app.session.view2d.maintain_zoom)) {
        return camera;
    }

    // A locked zoom also holds the magnification of the initial fit
    camera.fit = false;
    camera.center = std::array::from_fn(|axis| camera.center[axis] * f64::from(size[axis]) / f64::from(previous[axis].max(1)));
    if !app.session.view2d.maintain_zoom {
        let longest_side = |extent: [u32; 2]| f64::from(extent[0].max(extent[1]).max(1));
        camera.zoom *= longest_side(previous) / longest_side(size);
    }

    camera.sanitized_for(image)
}

/// The revision of the picture: the cooked image and every setting that changes its texels. `generation` counts the
/// background files loaded, so loading the same path again, after the file changed, draws it again.
pub(super) fn revision(shown: &Shown, view: &View2d, generation: u64) -> Revision {
    let mut hasher = DefaultHasher::new();
    (shown.key, &view.channel, view.srgb, view.premultiplied, view.checkerboard, &view.background, background_share(view), generation).hash(&mut hasher);
    Revision::new(hasher.finish())
}

/// Keep the cooked RGBA source at its native dimensions through provisional resizes. A device image keeps no host
/// pixels: the window draws it on the device, and `None` says so
pub(super) fn display_source(app: &mut MaterialCraftApp, shown: &Shown, revision: Revision) -> Option<Arc<Vec<u8>>> {
    let state = &mut app.view2d;
    let settings = &app.session.view2d;
    state.shown_background = state.active_background(settings).cloned().map(|image| {
        let share = background_share(settings);
        let black_backdrop = !shown.image.is_gray() && !settings.checkerboard;

        // A path can be reloaded with different pixels
        if let Some(mut mix) = state.shown_background.take().filter(|mix| Arc::ptr_eq(&mix.image, &image)) {
            mix.share = share;
            mix.black_backdrop = black_backdrop;
            return mix;
        }

        super::background_mix::BackgroundMix::new(image, share, black_backdrop)
    });

    let source_size = shown.image.size();
    state.provisional_size = (source_size != shown.size).then_some(shown.size);
    state.shown_premultiplied = settings.premultiplied;
    let source_revision = Revision::of(&(shown.key, &settings.channel, settings.srgb));
    let host = match &shown.image {
        ShownImage::Host(image) => image,
        ShownImage::Device(image) => {
            if state.shown_revision != Some(revision) || state.device_shown.is_none() {
                state.shown = None;
                state.device_shown = Some((Arc::clone(image), app.session.view2d.clone()));
                state.shown_revision = Some(revision);
                state.source_revision = None;
            }
            return None;
        }
    };

    state.shown_revision = Some(revision);
    if state.source_revision == Some(source_revision)
        && let Some((_, _, pixels)) = &state.shown
    {
        return Some(Arc::clone(pixels));
    }

    let pixels = Arc::new(super::display::display_pixels(host, &app.session.view2d));
    state.shown = Some((source_size[0], source_size[1], Arc::clone(&pixels)));
    state.device_shown = None;
    state.source_revision = Some(source_revision);

    // Release the previous device texture when switching to host pixels
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(gpu) = state.gpu.as_mut().filter(|gpu| gpu.holds_picture()) {
        gpu.release();
    }

    Some(pixels)
}

/// The device picture of a device image, with the display settings the host path applies to its pixels
#[cfg(not(target_arch = "wasm32"))]
fn device_picture<'a>(
    ctx: &egui::Context,
    gpu: Option<&'a mut super::device_display::DeviceDisplay>,
    shown: &Shown,
    settings: &View2d,
    all_channels: bool,
    background: Option<&'a Image>,
) -> Option<super::device_picture::DevicePicture<'a>> {
    let ShownImage::Device(image) = &shown.image else { return None };
    let gpu = gpu?;
    let black_backdrop = all_channels && !settings.checkerboard;
    let settings = materialcraft_render::image_display::DisplaySettings {
        channel: super::display::isolated_channel(&settings.channel).map(|channel| channel as u32),
        srgb: settings.srgb,
        premultiplied: settings.premultiplied,
        black_backdrop,
        background_mix: background.map_or(0, |_| background_share(settings)),
        factor: 1,
    };
    Some(super::device_picture::DevicePicture {
        extent: if settings.background_mix > 0 { shown.size } else { image.size },
        ctx: ctx.clone(),
        gpu,
        image: Arc::clone(image),
        settings,
        background,
    })
}

/// The raster display of a device picture, which the window's device draws at the size the display lays it out at.
/// A measuring run of the canvas body keeps the held texture, so the device draws once per pass
#[cfg(not(target_arch = "wasm32"))]
fn device_display<'a>(
    device: &'a mut Option<super::device_picture::DevicePicture<'_>>,
    size: [u32; 2],
    pixels_per_point: f32,
    measuring: bool,
) -> RasterDisplay<'a> {
    let pixels = PixelSize::new(size[0], size[1]);
    let Some(device) = device else { return RasterDisplay::provided(tr("Image"), pixels, |_| None) };
    if measuring {
        RasterDisplay::provided(tr("Image"), pixels, move |_| device.gpu.held())
    } else {
        RasterDisplay::provided(tr("Image"), pixels, move |laid_out| device.texture(laid_out, pixels_per_point, false))
    }
}

/// The raster display of a tiled device picture: it paints one quad over the whole view, under the checkerboard when
/// `checkerboard`, sampling a texture that repeats once per image, so the tiling has no copy limit and the copies blend
/// across their seams as the host path's wrapping texture does. A measuring run keeps the held texture.
#[cfg(not(target_arch = "wasm32"))]
fn device_tiled_display<'a>(
    device: &'a mut Option<super::device_picture::DevicePicture<'_>>,
    size: [u32; 2],
    pixels_per_point: f32,
    measuring: bool,
    checkerboard: bool,
) -> RasterDisplay<'a> {
    let paint = AppPaint::new(move |painter: &ContentPainterCx<'_>, view: CanvasView| {
        let document = craft_behavior::kurbo::Rect::new(0.0, 0.0, f64::from(size[0]), f64::from(size[1]));
        let image = view.quad(document);
        let area = view.visible();
        if !(area.width() > 0.0 && area.height() > 0.0 && area.x0.is_finite() && area.y0.is_finite() && area.x1.is_finite() && area.y1.is_finite()) {
            return;
        }

        let covered = view.quad(area);
        let mut shapes = Vec::with_capacity(2);
        if checkerboard {
            let style = painter.style_cx();

            // Match the raster checkerboard at the top-left corner
            shapes.push(checker().shape(painter.painter.ctx(), style.tokens, craft_ui::primitives::CheckerArea::Quad(covered), image[0]));
        }

        // Keep one texel per screen pixel of each copy
        let laid_out = vec2(image[0].distance(image[1]), image[0].distance(image[3]));
        let texture = match device {
            Some(device) if measuring => device.gpu.held(),
            Some(device) => device.texture(laid_out, pixels_per_point, true),
            None => None,
        };
        if let Some(texture) = texture {
            shapes.push(wrapped_quad(texture, covered, area, size));
        }

        painter.data_shapes(shapes);
    });
    RasterDisplay::painted(tr("Image"), PixelSize::new(size[0], size[1]), paint)
}

/// The browser shows every image from the host
#[cfg(target_arch = "wasm32")]
fn device_tiled_display<'a>(_: &'a mut Option<()>, size: [u32; 2], _: f32, _: bool, _: bool) -> RasterDisplay<'a> {
    RasterDisplay::provided(tr("Image"), PixelSize::new(size[0], size[1]), |_| None)
}

/// One quad of `texture` over the document area `area`, on screen at `corners`, for a texture that repeats once per
/// image of `size` pixels
#[cfg(not(target_arch = "wasm32"))]
fn wrapped_quad(texture: egui::TextureId, corners: [Pos2; 4], area: craft_behavior::kurbo::Rect, size: [u32; 2]) -> Shape {
    let [width, height] = size.map(|side| f64::from(side.max(1)));

    // Measure from the top-left copy to keep coordinates small after long pans
    let (x, y) = ((area.x0 / width).floor(), (area.y0 / height).floor());
    let [u0, v0, u1, v1] = [area.x0 / width - x, area.y0 / height - y, area.x1 / width - x, area.y1 / height - y].map(|uv| uv as f32);
    let uv = [pos2(u0, v0), pos2(u1, v0), pos2(u1, v1), pos2(u0, v1)];

    let mut mesh = egui::Mesh::with_texture(texture);
    mesh.vertices.extend(corners.iter().zip(uv).map(|(&pos, uv)| egui::epaint::Vertex { pos, uv, color: Color32::WHITE }));
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    Shape::mesh(mesh)
}

/// The view's transparency checkerboard
fn checker() -> Checker {
    Checker::new().size(CHECKER_SIDE).colors(DataColor::new(CHECKER_LIGHT), DataColor::new(CHECKER_DARK))
}

/// The browser shows every image from the host
#[cfg(target_arch = "wasm32")]
fn device_display<'a>(_: &'a mut Option<()>, size: [u32; 2], _: f32, _: bool) -> RasterDisplay<'a> {
    RasterDisplay::provided(tr("Image"), PixelSize::new(size[0], size[1]), |_| None)
}

/// The view of `image` through the saved camera in `area`, with the physical size's proportions
pub(super) fn image_view(app: &MaterialCraftApp, area: Rect, size: [u32; 2]) -> CanvasView {
    app.ui.image_camera.view(area).aspect(f64::from(physical_stretch(app, size)))
}

/// Where `view` draws an image of `size` pixels on screen
fn tile(view: &CanvasView, size: [u32; 2]) -> Rect {
    let far = Point::new(f64::from(size[0]), f64::from(size[1]));
    Rect::from_two_pos(view.to_screen(Point::ZERO), view.to_screen(far))
}

/// How much wider the image is drawn so it has the proportions of the graph's physical size
fn physical_stretch(app: &MaterialCraftApp, size: [u32; 2]) -> f32 {
    if !app.session.view2d.physical_size {
        return 1.0;
    }

    let Ok(graph) = super::pinned_image::graph(app).get(&app.session) else { return 1.0 };
    stretch_for(graph.physical_size, size)
}

/// The width factor that gives a `pixels` sized image the proportions of `physical`; 1 without a physical size
fn stretch_for(physical: [f32; 3], pixels: [u32; 2]) -> f32 {
    let [width, height, _] = physical;
    if !(width > 0.0 && height > 0.0) {
        return 1.0;
    }

    let stretch = (width / height) / (pixels[0].max(1) as f32 / pixels[1].max(1) as f32);
    if stretch.is_finite() { stretch.clamp(1.0 / MAX_PHYSICAL_STRETCH, MAX_PHYSICAL_STRETCH) } else { 1.0 }
}

/// A primary press or drag places the color sampler independently of the live pointer readout.
struct SamplerTool {
    size: [u32; 2],
    tiled: bool,
    /// Where a press or drag of this pass placed the sampler, as fractions of the image
    picked: Option<[f32; 2]>,
}

impl SamplerTool {
    fn pick(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        if let Some(space) = cx.space()
            && let Some(fraction) = fraction_under(pointer.pos, tile(&space.view, self.size), self.tiled)
        {
            self.picked = Some(fraction);
        }
    }
}

impl CanvasTool for SamplerTool {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.pick(pointer, cx);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.pick(pointer, cx);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the sampler reads the pixel under the pointer; view.2d {sampler} places it by fractions of the image")
    }
}

/// The tile edge while tiled, the UV layout and the sampler mark, over the image `view` shows
fn paint_overlays(painter: &ContentPainterCx<'_>, view: &CanvasView, size: [u32; 2], tiled: bool, edges: Option<&[[Pos2; 2]]>, sampler: Option<[f32; 2]>) {
    let ink = ViewportInk::of(&painter.style_cx());
    let tile = tile(view, size);
    if tiled {
        painter.data_shapes([Shape::rect_stroke(tile, 0.0, Stroke::new(1.0, rgba_color(ink.accent)), StrokeKind::Outside)]);
    } else {
        painter.data_shapes([Shape::rect_stroke(tile, 0.0, Stroke::new(1.0, rgba_color(ink.frame)), StrokeKind::Outside)]);
    }
    if let Some(edges) = edges {
        super::uv_overlay::paint(painter, view, edges, size, ink.accent);
    }
    if let Some([x, y]) = sampler {
        sampler_mark(painter, pos2(tile.left() + x * tile.width(), tile.top() + y * tile.height()));
    }
}

/// A ring with a cross through it, dark under light so it shows on any image
fn sampler_mark(painter: &ContentPainterCx<'_>, center: Pos2) {
    let mut shapes = Vec::new();
    for (width, color) in [(3.0, Color32::from_black_alpha(160)), (1.0, Color32::WHITE)] {
        let stroke = Stroke::new(width, color);
        shapes.push(Shape::circle_stroke(center, SAMPLER_RADIUS, stroke));
        for reach in [vec2(SAMPLER_RADIUS + 3.0, 0.0), vec2(0.0, SAMPLER_RADIUS + 3.0)] {
            shapes.push(Shape::line_segment([center - reach, center - reach * 0.4], stroke));
            shapes.push(Shape::line_segment([center + reach * 0.4, center + reach], stroke));
        }
    }
    painter.data_shapes(shapes);
}

/// The size, kind and bit depth of the image at the bottom-left corner of `rect`, on a dark backing so it reads over
/// any image, and the rendering status. It senses nothing, so every press
/// stays the canvas's.
fn size_line(ui: &mut Ui, rect: Rect, shown: &Shown, information: bool, held: Option<&str>) {
    let kind = if shown.image.is_gray() { tr("Grayscale") } else { "RGBA" };
    let [image_width, image_height] = shown.image.size();
    let [width, height] = shown.size;
    let mut line = if information { format!("{width} x {height} ({kind}, {}bpc)", shown.bits) } else { String::new() };

    if let Some([width, height]) = shown.refining_to {
        if !line.is_empty() {
            line.push_str(" · ");
        }
        if let Some(status) = held {
            line.push_str(status);
            if shown.draft {
                line.push_str(" · ");
                line.push_str(&crate::i18n::trf("{width} × {height} draft", &[("width", &image_width), ("height", &image_height)]));
            }
        } else if shown.draft {
            line.push_str(&crate::i18n::trf("Rendering · {width} × {height} draft", &[("width", &image_width), ("height", &image_height)]));
        } else if shown.size == [image_width, image_height] {
            line.push_str(&crate::i18n::trf("Rendering Parent Size {width} × {height}", &[("width", &width), ("height", &height)]));
        } else {
            line.push_str(&crate::i18n::trf("Rendering · resized from {width} × {height}", &[("width", &image_width), ("height", &image_height)]));
        }
    }

    if line.is_empty() {
        return;
    }

    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let ink = ViewportInk::of(&cx);
    let surface = cx.tokens.color.surface.canvas;
    let lettering = craft_theme::ensure_contrast(ink.text, surface, 4.5);
    let size = cx.tokens.typography.get(craft_theme::TypeRole::Caption).size;
    let inset = env.tokens.space.pad.regular;
    let pad = env.tokens.space.pad.control;

    let mut corner = ui.new_child(UiBuilder::new().max_rect(rect.shrink(inset)).layout(Layout::bottom_up(Align::Min)));
    let backing = corner.painter().add(Shape::Noop);
    let run = DocRun::new(line, FontRef::proportional(), size, DataColor::new(rgba_color(lettering)));
    let text = Text::spans(&[run]).show(&mut corner);
    ui.ctx().accesskit_node_builder(text.id, |node| node.set_live(egui::accesskit::Live::Polite));
    corner.painter().set(backing, Shape::rect_filled(text.rect.expand(pad), env.tokens.shape.radius.sm, rgba_color(surface)));
}

/// The position under `pointer` as fractions of the image; with tiling every repeat counts as the image
fn fraction_under(pointer: Pos2, tile: Rect, tiled: bool) -> Option<[f32; 2]> {
    if !tile.is_positive() {
        return None;
    }

    let fraction = [(pointer.x - tile.left()) / tile.width(), (pointer.y - tile.top()) / tile.height()];
    if tiled {
        Some(fraction.map(|coordinate| coordinate.rem_euclid(1.0)))
    } else {
        fraction.iter().all(|coordinate| (0.0..1.0).contains(coordinate)).then_some(fraction)
    }
}

/// The share of the background image in what shows, in thousandths
pub(super) fn background_share(view: &View2d) -> u32 {
    (view.background_mix.clamp(0.0, 1.0) * MIX_ONE as f32).round() as u32
}

/// Selecting the same path again reloads it through the window command
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn pick_background(app: &mut MaterialCraftApp, path: &str) {
    app.run("view.2d", json!({"background": path}));
}

/// Decode before changing the session and install only after all command parameters have been accepted.
pub(crate) fn with_background(
    app: &mut MaterialCraftApp,
    id: &str,
    params: &serde_json::Value,
    execute: impl FnOnce(&mut materialcraft_engine::Session) -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String> {
    if id != "view.2d" || params.get("background").is_none() {
        return execute(&mut app.session);
    }

    let replacement = match params["background"].as_str().filter(|path| !path.is_empty()) {
        Some(path) => {
            let image = load_background(path).map_err(|error| format!("{}: {error}", tr("The background image could not be shown")))?;
            Some((path.to_owned(), Some(Arc::new(image))))
        }
        None => None,
    };
    let result = execute(&mut app.session)?;

    // A hidden viewport may never draw again to release its old composite
    let state = &mut app.view2d;
    if state.shown_background.take().is_some() {
        state.shown_revision = None;
        state.device_shown = None;
    }

    #[cfg(not(target_arch = "wasm32"))]
    if state.background.is_some()
        && let Some(gpu) = &mut state.gpu
    {
        gpu.release();
    }

    state.background = replacement;
    state.background_generation = state.background_generation.wrapping_add(1);

    Ok(result)
}

/// The decoded background image, read again only when another file is chosen
fn background(app: &mut MaterialCraftApp) -> Option<Arc<Image>> {
    let Some(path) = app.session.view2d.background.as_ref() else {
        app.view2d.background = None;
        return None;
    };

    if app.view2d.background.as_ref().is_none_or(|(loaded, _)| loaded != path) {
        let path = path.clone();
        let image = match load_background(&path) {
            Ok(image) => Some(Arc::new(image)),
            Err(error) => {
                app.toast(format!("{}: {error}", tr("The background image could not be shown")), true);
                None
            }
        };
        app.view2d.background = Some((path, image));
    }

    app.view2d.background.as_ref().and_then(|(_, image)| image.clone())
}

#[cfg(not(target_arch = "wasm32"))]
fn load_background(path: &str) -> Result<Image, String> {
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;

    // A pipe can report zero bytes but block the draw path indefinitely on read
    if !metadata.is_file() {
        return Err(format!("{path}: not a regular file"));
    }

    if metadata.len() > MAX_BACKGROUND_BYTES {
        return Err(format!("{path} is larger than {} MB", MAX_BACKGROUND_BYTES >> 20));
    }

    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    materialcraft_engine::formats::decode(&bytes, false).map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
fn load_background(_: &str) -> Result<Image, String> {
    Err("the browser cannot read files by path".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::core::NodeId;

    #[cfg(unix)]
    #[test]
    fn a_device_file_is_rejected_before_the_background_read() {
        let error = load_background("/dev/null").err().unwrap();

        assert!(error.contains("not a regular file"), "{error}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn picking_backgrounds_reloads_the_same_path_and_releases_replaced_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("background.png");
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let path_str = path.to_str().unwrap();
        let mut released = Vec::new();

        for value in [40, 100, 180] {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([value, 0, 0, 255])).save(&path).unwrap();
            let generation = app.view2d.background_generation;

            pick_background(&mut app, path_str);

            let image = app.view2d.background.as_ref().unwrap().1.as_ref().unwrap();
            assert_eq!(image.to_rgba8_display()[0], value);
            assert!(app.view2d.background_generation > generation);
            assert!(released.iter().all(|image: &std::sync::Weak<Image>| image.upgrade().is_none()));
            released.push(Arc::downgrade(image));
        }

        let previous = app.view2d.background.as_ref().unwrap().1.as_ref().unwrap().clone();
        let generation = app.view2d.background_generation;
        std::fs::write(&path, b"not an image").unwrap();
        pick_background(&mut app, path_str);

        assert!(Arc::ptr_eq(&previous, app.view2d.background.as_ref().unwrap().1.as_ref().unwrap()));
        assert_eq!(app.view2d.background_generation, generation);
        assert!(app.toasts.iter().any(|toast| toast.error));

        drop(previous);
        app.run("view.2d", json!({"background": null})).unwrap();
        assert!(background(&mut app).is_none());
        assert!(released.iter().all(|image| image.upgrade().is_none()));
    }

    #[test]
    fn background_rejection_keeps_the_previous_window_image() {
        rejected_background(|app, params| app.run("view.2d", params).is_some());
    }

    #[test]
    fn background_rejection_keeps_the_previous_control_image() {
        rejected_background(|app, params| {
            let request = json!({"id": "view.2d", "params": params});
            crate::control::handle(app, &egui::Context::default(), "command.run", &request)["ok"].as_bool().unwrap()
        });
    }

    fn rejected_background(run: impl Fn(&mut MaterialCraftApp, serde_json::Value) -> bool) {
        let directory = tempfile::tempdir().unwrap();
        let good = directory.path().join("good.png");
        let bad = directory.path().join("bad.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).save(&good).unwrap();
        std::fs::write(&bad, b"corrupt").unwrap();
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        assert!(run(&mut app, json!({"background": good})));
        let previous = background(&mut app).unwrap();
        let settings = app.session.view2d.clone();

        let accepted = run(&mut app, json!({"background": bad, "backgroundMix": 1.0}));

        assert!(!accepted, "the window must report decode failure");
        assert_eq!(app.session.view2d, settings);
        assert!(Arc::ptr_eq(&previous, &background(&mut app).unwrap()));

        image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255])).save(&good).unwrap();
        assert!(!run(&mut app, json!({"background": good, "channel": "bad"})));
        assert!(Arc::ptr_eq(&previous, &background(&mut app).unwrap()));

        assert!(run(&mut app, json!({"background": good})));
        assert_eq!(background(&mut app).unwrap().to_rgba8_display()[..4], [0, 255, 0, 255]);
    }

    #[test]
    fn background_clear_releases_the_last_composite_without_another_draw() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let background = Arc::new(Image::filled(8, 8, materialcraft_engine::image::Kind::Color, [1.0; 4]));
        let weak = Arc::downgrade(&background);
        app.session.view2d.background = Some("generated".into());
        app.view2d.background = Some(("generated".into(), Some(background)));
        let image = Image::filled(2, 2, materialcraft_engine::image::Kind::Color, [0.5; 4]);
        let shown = Shown { node: NodeId(0), image: ShownImage::Host(image), size: [2; 2], key: 1, levels: None, bits: "32", refining_to: None, draft: false };
        display_source(&mut app, &shown, Revision::new(1));
        assert!(app.view2d.screenshot_pixels().is_some());

        app.run("view.2d", json!({"background": null})).unwrap();

        assert!(weak.upgrade().is_none(), "a hidden viewport must release the removed image");
        assert!(app.view2d.screenshot_pixels().is_none(), "wait for the next displayed frame");
    }

    #[test]
    fn enlarging_a_two_pixel_preview_to_8k_keeps_only_its_source_allocation() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let image = Image::filled(2, 2, materialcraft_engine::image::Kind::Color, [0.5; 4]);
        let mut shown =
            Shown { node: NodeId(0), image: ShownImage::Host(image), size: [2; 2], key: 1, levels: None, bits: "32", refining_to: None, draft: false };
        let revision = revision(&shown, &app.session.view2d, app.view2d.background_generation);
        let original = display_source(&mut app, &shown, revision).unwrap();

        shown.size = [8192; 2];
        let enlarged = display_source(&mut app, &shown, revision).unwrap();
        assert!(Arc::ptr_eq(&original, &enlarged));
        assert_eq!(app.view2d.provisional_size, Some(shown.size));
        assert_eq!(enlarged.len(), 2 * 2 * 4);
    }

    #[test]
    fn changing_the_background_mix_reuses_the_foreground_pixel_buffer() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let size = [1024, 1024];
        let background = Arc::new(Image::filled(16, 16, materialcraft_engine::image::Kind::Color, [0.8; 4]));
        app.session.view2d.background = Some("generated".into());
        app.view2d.background = Some(("generated".into(), Some(background)));
        let mut conversions = 0;

        for key in 1..=3 {
            let image = Image::filled(size[0], size[1], materialcraft_engine::image::Kind::Color, [key as f32 / 4.0; 4]);
            let shown = Shown { node: NodeId(0), image: ShownImage::Host(image), size, key, levels: None, bits: "32", refining_to: None, draft: false };
            app.session.view2d.background_mix = 0.0;
            let initial_revision = revision(&shown, &app.session.view2d, app.view2d.background_generation);
            let initial = display_source(&mut app, &shown, initial_revision).unwrap();
            let mut last = initial.clone();

            for share in [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0] {
                app.session.view2d.background_mix = share;
                let revision = revision(&shown, &app.session.view2d, app.view2d.background_generation);
                let next = display_source(&mut app, &shown, revision).unwrap();
                conversions += usize::from(!Arc::ptr_eq(&last, &next));
                assert_eq!(next.as_slice(), initial.as_slice());
                assert_eq!(app.view2d.shown_revision, Some(revision));
                last = next;
            }
        }

        assert_eq!(conversions, 0, "{conversions} foreground conversions during 30 mix changes");
    }

    #[test]
    fn a_hidden_2d_frame_follows_its_pin_and_drops_when_its_document_closes() {
        use crate::docking::Panel;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        let add_image = |app: &mut MaterialCraftApp| {
            let graph = app.session.graph_mut().unwrap();
            graph.size = [4; 2];
            let node = graph.add_node("uniform", [0.0; 2]);
            app.session.selection = vec![node];
            app.session.cook();
            node
        };
        let draw = |app: &mut MaterialCraftApp| {
            let shown = Shown::current(app).unwrap();
            ctx.run_ui(Default::default(), |ui| show(app, ui, Some(&shown))).textures_delta.clear();
            Arc::downgrade(&app.view2d.shown.as_ref().unwrap().2)
        };
        let document = app.session.document_id;
        let first = add_image(&mut app);
        let pixels = draw(&mut app);
        assert!(crate::view2d::toggle_pin(&mut app));
        app.ui.dock.close(Panel::View2d);

        app.run("file.new", json!({"name":"Other","template":"empty","newPackage":true})).unwrap();
        let second = add_image(&mut app);
        assert_eq!(first, second);
        assert!(app.view2d.screenshot_pixels().is_some(), "the pinned image still exists");

        app.run("package.close", json!({"document":document,"discard":true})).unwrap();
        assert!(Shown::current(&app).is_some(), "the other package reuses the node ID");
        assert!(pixels.upgrade().is_none());
        assert!(app.view2d.screenshot_pixels().is_none());

        app.ui.dock.toggle(Panel::View2d);
        let pixels = draw(&mut app);
        app.ui.dock.close(Panel::View2d);
        app.run("graph.select", json!({"ids":[second]})).unwrap();
        assert!(app.view2d.screenshot_pixels().is_some(), "the active image is unchanged");

        app.run("package.close", json!({"discard":true})).unwrap();
        assert!(pixels.upgrade().is_none());
        assert!(app.view2d.screenshot_pixels().is_none());
    }

    #[test]
    fn an_empty_view_releases_the_previous_image_and_screenshot() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let bytes = 2048 * 64 * 4;

        for index in 0..8u64 {
            let image = Image::filled(2048, 64, materialcraft_engine::image::Kind::Color, [index as f32 / 8.0; 4]);
            let shown = Shown {
                node: NodeId(0),
                image: ShownImage::Host(image),
                size: [2048, 64],
                key: index + 1,
                levels: None,
                bits: "32",
                refining_to: None,
                draft: false,
            };
            let revision = revision(&shown, &app.session.view2d, app.view2d.background_generation);
            display_source(&mut app, &shown, revision);
            let retained = app.view2d.shown.as_ref().map_or(0, |(_, _, pixels)| pixels.capacity());
            assert!(retained <= bytes, "the screenshot buffer holds no more than the image: {retained} bytes");
            app.view2d.histogram =
                Some((1, crate::view2d::histogram::Histogram { series: vec![[0; crate::view2d::histogram::BINS]], pixels: 0, used: [0.0, 1.0] }));
            app.view2d.image_size = Some([2048, 64]);
            app.view2d.hover = Some([1, 1]);

            release(&mut app);

            assert!(app.view2d.shown.is_none(), "an empty view must not return an obsolete screenshot");
            assert!(!app.view2d.shown_premultiplied && app.view2d.histogram.is_none());
            assert!(app.view2d.image_size.is_none() && app.view2d.hover.is_none());
        }
    }

    /// The rect strokes among the shapes, nested shapes included
    fn rect_strokes(shapes: &[egui::epaint::ClippedShape]) -> Vec<(Rect, Stroke)> {
        fn walk(shape: &Shape, found: &mut Vec<(Rect, Stroke)>) {
            match shape {
                Shape::Vec(inner) => inner.iter().for_each(|shape| walk(shape, found)),
                Shape::Rect(rect) if rect.stroke.width > 0.0 => found.push((rect.rect, rect.stroke)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut found));
        found
    }

    #[test]
    fn a_thin_dark_frame_marks_the_edge_of_the_image_and_tiling_swaps_it_for_the_tile_edge() {
        use egui_kittest::kittest::Queryable;

        const SIDE: u32 = 256;
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.run("file.new", json!({"template": "empty", "size": SIDE})).unwrap();
        let node = app.run("graph.node.add", json!({"def": "uniform", "params": {"color_mode": false}})).unwrap()["id"].as_u64().unwrap();
        app.run("view.2d", json!({"node": node})).unwrap();
        app.session.cook();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(900.0, 640.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                |ui, (app, surround): &mut (MaterialCraftApp, Option<Color32>)| {
                    *surround = pasteboard(ui).fill().map(|fill| fill.0);
                    super::super::show(app, ui);
                },
                (app, None),
            );
        harness.run();

        let area = harness.get_by_label("2D view").rect();
        let side = harness.state().0.ui.image_camera.zoom as f32 * SIDE as f32;
        let is_image =
            |(rect, _): &(Rect, Stroke)| (rect.width() - side).abs() < 3.0 && (rect.height() - side).abs() < 3.0 && area.contains_rect(rect.shrink(2.0));
        let surround = harness.state().1.expect("the actual pasteboard fill");
        let darker = |color: Color32| color.r() < surround.r() && color.g() < surround.g() && color.b() < surround.b();
        let plain = rect_strokes(&harness.output().shapes);
        let frame = plain.iter().find(|stroke| is_image(stroke)).expect("a stroke around the image");
        assert!(darker(frame.1.color), "the frame is darker than the pasteboard {surround:?}: {frame:?}");

        harness.state_mut().0.run("view.2d", json!({"tiled": true})).unwrap();
        harness.run();

        let tiled = rect_strokes(&harness.output().shapes);
        assert!(!tiled.iter().any(|(rect, stroke)| is_image(&(*rect, *stroke)) && darker(stroke.color)), "{tiled:?}");
    }

    #[test]
    fn a_pointer_reads_the_image_under_it_and_every_repeat_when_tiled() {
        let tile = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0));

        assert_eq!(fraction_under(pos2(150.0, 75.0), tile, false), Some([0.25, 0.25]));
        assert_eq!(fraction_under(pos2(99.0, 75.0), tile, false), None, "outside a single image");
        assert_eq!(fraction_under(pos2(300.0, 75.0), tile, false), None, "the far edge belongs to no pixel");
        assert_eq!(fraction_under(pos2(350.0, -25.0), tile, true), Some([0.25, 0.25]), "one repeat right and one up");
        assert_eq!(fraction_under(pos2(150.0, 75.0), Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 0.0)), true), None);
    }

    #[test]
    fn the_physical_size_sets_the_proportions_and_a_missing_one_changes_nothing() {
        assert_eq!(stretch_for([2.0, 1.0, 0.0], [512, 512]), 2.0);
        assert_eq!(stretch_for([1.0, 1.0, 0.0], [1024, 512]), 0.5);
        assert_eq!(stretch_for([0.0, 0.0, 0.0], [512, 512]), 1.0);
        assert_eq!(stretch_for([f32::NAN, 1.0, 0.0], [512, 512]), 1.0);
        assert_eq!(stretch_for([1.0e9, 1.0, 0.0], [512, 512]), MAX_PHYSICAL_STRETCH);
    }
}
