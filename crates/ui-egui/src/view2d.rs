//! The 2D view and its Information and Histogram panels share a preview source. Standalone
//! hosts embed both panels below the canvas. The workspace docks each panel independently.

mod background_mix;
mod bottom_toolbar;
#[cfg(not(target_arch = "wasm32"))]
mod device_display;
#[cfg(not(target_arch = "wasm32"))]
mod device_picture;
mod display;
mod histogram;

/// Channel counts shared by the image view and the Levels inspector.
pub(crate) fn channel_bins(image: &materialcraft_engine::image::Image, channel: materialcraft_engine::HistogramChannel) -> Vec<[u32; histogram::BINS]> {
    histogram::Histogram::of(image, channel).series
}

mod histogram_panel;
mod histogram_selection;
mod image_source;
mod information_panel;
mod output_choice;
mod picture_source;
mod pinned_image;
mod pixel_readout;
mod shown;
mod shown_image;
#[cfg(not(target_arch = "wasm32"))]
mod suspended_preview;
mod texel_probe;
mod texel_read;
mod top_toolbar;
mod uv_overlay;
mod view2d_state;
mod viewport;

use craft_behavior::IconId;
use craft_behavior::canvas::{ZoomFloor, ZoomScheme};
use craft_behavior::kurbo::Point;
use craft_ui::contract::{LeastHeight, MostHeight, Pad, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::with_env;
use craft_ui::sections::{HeaderAction, Panel};
use egui::{Rect, Ui};
use serde_json::json;

use crate::MaterialCraftApp;
use crate::commands::VIEW2D_SCOPE;
use crate::i18n::tr;
use crate::state::ImageCamera;
pub(crate) use bottom_toolbar::CHANNELS;
pub(crate) use picture_source::displayed_node;
use shown::Shown;
pub use view2d_state::View2dState;

/// The most of the view's height the panels take, so a short view keeps showing the image
const PANELS_SHARE: f32 = 0.5;
/// The shares of the panel row the Information and Histogram panels take side by side
const INFORMATION_WEIGHT: f32 = 55.0;
const HISTOGRAM_WEIGHT: f32 = 45.0;

/// How many zoom rungs the 2D view steps through: `0.02 × 1.2ⁿ` up to 64 points per pixel.
const RUNG_COUNT: usize = 45;

/// The rungs `0.02 × 1.2ⁿ`, in points per image pixel.
const RUNGS: [f64; RUNG_COUNT] = rungs();

const fn rungs() -> [f64; RUNG_COUNT] {
    let mut rungs = [0.0; RUNG_COUNT];
    let (mut at, mut rung) = (0, 0.02);
    while at < RUNG_COUNT {
        rungs[at] = rung;
        rung *= 1.2;
        at += 1;
    }
    rungs
}

/// The 2D view's zoom range in points per image pixel: Zoom In and Out step by 1.2 from 2 % up to 6400 %, and a fit
/// may go below the lowest rung until the image's shorter side is 2 pixels. Used unscaled it counts in points per
/// pixel (`ImageCamera::sanitized`); the canvas takes it `.with_hundred(pixels_per_point)`, so 100 % is one point per
/// image pixel at any interface scale.
pub const ZOOM_SCHEME: ZoomScheme = ZoomScheme::new(&RUNGS, ZoomFloor::ShorterSide(2.0), 64.0);

/// The window title of the 2D view: what it shows, then the view's name.
pub fn title(app: &MaterialCraftApp) -> String {
    let name = image_name(app);
    format!("{} - {}", name.unwrap_or_default(), tr("2D View").to_uppercase())
}

/// The name of what is shown: the port of a node with several outputs, else the node
fn source_name(app: &MaterialCraftApp, node: materialcraft_engine::core::NodeId, port: usize) -> Option<String> {
    let ports = app.session.output_ports(node);
    if ports.len() > 1
        && let Some(name) = ports.get(port)
    {
        return Some(name.clone());
    }

    app.session.graph().ok()?.node(node).ok().map(crate::graph::image_label)
}

fn image_name(app: &MaterialCraftApp) -> Option<String> {
    if let Some(pin) = &app.view2d.pinned {
        return pin.name.clone();
    }

    let (node, port) = app.session.view2d_target()?;
    source_name(app, node, port)
}

pub(crate) use pinned_image::{active_target, is_pinned, pinned_source, toggle_pin};
pub(crate) use viewport::with_background;

/// Resolve the pin before checking which document still owns the displayed frame.
pub(crate) fn refresh_pin(app: &mut MaterialCraftApp, command: &str) {
    pinned_image::refresh_pin(app, command);
    viewport::release_stale_hidden(app, command);
}

/// Pan in the same coordinates the viewport uses to display the physical image.
pub(crate) fn current_view(app: &MaterialCraftApp, area: Rect) -> Option<craft_behavior::CanvasView> {
    Some(viewport::image_view(app, area, app.view2d.image_size?))
}

/// The shown image's rect, computed from the `ImageCamera` view in `area`; `None` with no image.
pub(crate) fn image_rect(app: &MaterialCraftApp, area: Rect) -> Option<Rect> {
    let size = Shown::current(app)?.size;
    let view = viewport::image_view(app, area, size);
    let far = Point::new(f64::from(size[0]), f64::from(size[1]));
    Some(Rect::from_two_pos(view.to_screen(Point::ZERO), view.to_screen(far)))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use viewport::pick_background;

/// The exact displayed frame for clipboard callers, including commands received between draw passes
pub(crate) fn copy_snapshot(app: &MaterialCraftApp) -> Result<Option<materialcraft_engine::DisplaySnapshot>, &'static str> {
    let Some(shown) = Shown::current(app) else { return Ok(None) };
    if shown.refining_to.is_some() {
        return Err(tr("The full-resolution image is not ready yet"));
    }

    if app.view2d.shown.is_none() && app.view2d.device_shown.is_none() {
        return Ok(None);
    }

    if app.view2d.provisional_size.is_some()
        || app.view2d.shown_revision != Some(viewport::revision(&shown, &app.session.view2d, app.view2d.background_generation))
    {
        return Err(tr("The updated image has not been drawn yet"));
    }

    // Delay a device readback until the displayed frame passes the revision checks
    let Some((width, height, pixels)) = app.view2d.copied_pixels()? else { return Ok(None) };

    // The background in the displayed frame is also part of the copy
    if let Some(background) = &app.view2d.shown_background {
        let size = [width, height];
        let mixed = background.pixels(size, size, &pixels, app.view2d.shown_premultiplied, false).ok_or_else(|| tr("Invalid displayed RGBA pixels"))?;

        return Ok(Some(materialcraft_engine::DisplaySnapshot::image(width, height, std::sync::Arc::new(mixed), true)));
    }

    Ok(Some(materialcraft_engine::DisplaySnapshot::image(width, height, pixels, app.view2d.shown_premultiplied)))
}

/// Runs the 2D view's command `id` (`view2d.fit`, `view2d.tiled`, `view2d.channel.*`); true when the id was its own.
/// A held key repeats it, as the view's keys always did.
pub(crate) fn fired(app: &mut MaterialCraftApp, id: &str) -> bool {
    let Some(command) = id.strip_prefix("view2d.") else { return false };
    match command {
        "actualPixels" => {
            app.ui.image_camera.zoom = 1.0;
            app.ui.image_camera.fit = false;
        }
        "fit" => app.ui.image_camera = ImageCamera::default(),
        "sampler" => {
            if app.session.view2d.information {
                app.view2d.sampler_paused = !app.view2d.sampler_paused;
            } else {
                app.view2d.sampler_paused = false;
                app.run("view.2d", json!({"information": true}));
            }
        }
        "tiled" => {
            let tiled = app.session.view2d.tiled;
            app.run("view.2d", json!({"tiled": !tiled}));
        }
        _ => {
            let Some(channel) = command.strip_prefix("channel.").filter(|channel| CHANNELS.iter().any(|(id, ..)| id == channel)) else { return false };
            app.run("view.2d", json!({"channel": channel}));
        }
    }
    true
}

/// A detached panel can be the only visible consumer of the preview. Keep the same
/// readback and pin fallback as the image canvas, whichever panel paints first.
fn panel_image(app: &mut MaterialCraftApp, ctx: &egui::Context) -> Option<Shown> {
    Shown::request_host(app, ctx);
    let shown = Shown::current(app)?;
    if let Some(pin) = &mut app.view2d.pinned {
        pin.image = Some(shown.clone());
    }
    Some(shown)
}

/// Remember the first available image before canvas input can redirect the selection.
pub(crate) fn remember_initial_image(app: &mut MaterialCraftApp) {
    // Running a command would commit text that the user can still cancel
    if app.pending_text.is_some() || app.view2d.pinned.is_some() {
        return;
    }

    let Ok(graph) = app.session.graph() else { return };
    if app.session.view2d.node.is_some_and(|id| app.view2d.source_exists(graph, id)) {
        return;
    }

    let Some((node, _)) = app.session.view2d_target() else { return };
    if let Some(port) = Shown::first_available_port(app, node) {
        app.run("view.2d", json!({"node": node, "port": port}));
    }
}

/// Show the self-contained image viewer, including its optional inline panels.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    image_view(app, ui, true);
}

/// The workspace provides its own dock for each optional panel.
pub(crate) fn show_docked(app: &mut MaterialCraftApp, ui: &mut Ui) {
    image_view(app, ui, false);
}

fn image_view(app: &mut MaterialCraftApp, ui: &mut Ui, inline: bool) {
    const FLOATING_BAR_CONTROLS: f32 = 18.0;
    let shown = panel_image(app, ui.ctx());
    let view = &app.session.view2d;
    let (information, histogram) = (shown.is_some() && view.information, shown.is_some() && view.histogram);
    if !view.information {
        app.view2d.sampler_paused = false;
    }

    // Moving to another screen can change the scale between passes
    let scheme = ZOOM_SCHEME.with_hundred(f64::from(ui.ctx().pixels_per_point()));

    Stack::new().gap(craft_ui::contract::Gap::None).fill().show(ui, |ui, _| {
        top_toolbar::show(app, ui, shown.as_ref());

        let bar = crate::viewport_toolbar::Toolbar::Image;
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        let side = tokens.size.control.sm + tokens.space.gap.tight;
        crate::viewport_toolbar::show(
            app,
            ui,
            &[(bar, FLOATING_BAR_CONTROLS * side)],
            |_, app, ui, _| {
                with_env(
                    ui,
                    |scope| {
                        scope.values.set(scheme);
                    },
                    |ui| bottom_toolbar::show(app, ui, shown.as_ref()),
                )
            },
            |app, ui| {
                Stack::new().fill().show(ui, |ui, _| {
                    with_env(
                        ui,
                        |scope| {
                            scope.values.set(scheme);
                        },
                        |ui| {
                            Row::new().fill().show(ui, |ui, _| {
                                if information {
                                    sampler_button(app, ui);
                                }

                                // The canvas needs focus for the view shortcuts to reach this scope
                                Stack::new().fill().command_scope(VIEW2D_SCOPE).show(ui, |ui, _| viewport::show(app, ui, shown.as_ref()));
                            });
                        },
                    );

                    if inline
                        && (information || histogram)
                        && let Some(shown) = &shown
                    {
                        panels(app, ui, shown, information, histogram);
                    }
                });
            },
        );
    });
}

/// The sampler starts active when Information opens. Toggling it keeps the pinned readout.
fn sampler_button(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let active = !app.view2d.sampler_paused;
    let mut sampling = active;
    let icon = IconSpec::svg(IconId::new("mc-picker"));
    crate::toolbar::option_toggle(tr("Color sampler"), &mut sampling, icon).tooltip(tr("Color sampler")).show(ui);
    if sampling != active {
        fired(app, "view2d.sampler");
    }
}

pub(crate) fn show_histogram(app: &mut MaterialCraftApp, ui: &mut Ui) {
    image_panel(app, ui, tr("Histogram"), Pad::Dialog, histogram_panel::show);
}

pub(crate) fn show_information(app: &mut MaterialCraftApp, ui: &mut Ui) {
    image_panel(app, ui, tr("Information"), Pad::None, information_panel::show);
}

/// The dock owns the title and its actions. The body scrolls when the dock is short.
fn image_panel(app: &mut MaterialCraftApp, ui: &mut Ui, title: &'static str, pad: Pad, body: fn(&mut MaterialCraftApp, &mut Ui, &Shown)) {
    let shown = panel_image(app, ui.ctx());

    Panel::new(title).pad(if shown.is_some() { pad } else { Pad::Dialog }).show(ui, |ui, _| {
        if let Some(shown) = &shown {
            body(app, ui, shown);
        } else {
            let hint = if is_pinned(app) { tr("Unpin the 2D view to inspect another image") } else { tr("Select a node with an image output in the graph") };
            Text::new(hint).shade(Shade::Muted).show(ui);
        }
    });
}

/// The standalone host has no dock, so the optional panels supply their own headers.
fn panels(app: &mut MaterialCraftApp, ui: &mut Ui, shown: &Shown, information: bool, histogram: bool) {
    Row::new().sizing(Sizing::FillWidth).most_height(MostHeight::Share(PANELS_SHARE)).least_height(LeastHeight::ViewPanels).show(ui, |ui, _| {
        if information {
            let panel = Panel::new(tr("Information")).pad(Pad::None).titled().actions([HeaderAction::Close]).fill_weight(INFORMATION_WEIGHT);
            if panel.show(ui, |ui, _| information_panel::show(app, ui, shown)).output.closed.is_some() {
                app.run("view.2d", json!({"information": false}));
            }
        }

        if information && histogram {
            Divider::vertical().show(ui);
        }

        if histogram {
            let panel = Panel::new(tr("Histogram")).pad(Pad::Dialog).titled().actions([HeaderAction::Close]).fill_weight(HISTOGRAM_WEIGHT);
            if panel.show(ui, |ui, _| histogram_panel::show(app, ui, shown)).output.closed.is_some() {
                app.run("view.2d", json!({"histogram": false}));
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_image(app: &mut MaterialCraftApp) {
    let Some(shown) = Shown::current(app).filter(|image| image.refining_to.is_none()) else { return };

    // Only read back the image when saving it
    let Some(image) = shown.image.materialized() else {
        app.toast(tr("The image could not be read from the GPU"), true);
        return;
    };

    let name = image_name(app).unwrap_or_else(|| "image".into());
    let dialog =
        craft_host::PickRequest::save("export").file_name(format!("{name}.png")).filter("PNG", &["png"]).filter("OpenEXR", &["exr"]).filter("TGA", &["tga"]);
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::SaveImage(Box::new(image)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn initial_preview_recovers_after_extraction_and_history() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        let source = app.run("graph.node.add", json!({"def":"uniform"})).unwrap()["id"].clone();
        let output = app.run("graph.node.add", json!({"def":"output"})).unwrap()["id"].clone();
        app.run("graph.connect", json!({"from":source,"to":output})).unwrap();
        app.run("view.2d", json!({"node":source})).unwrap();
        remember_initial_image(&mut app);
        app.run("graph.select", json!({"ids":[source]})).unwrap();
        let instance = app.run("graph.createFromSelection", json!({"ids":[source]})).unwrap()["instance"].clone();

        for (command, expected) in [(None, &instance), (Some("edit.undo"), &source), (Some("edit.redo"), &instance)] {
            if let Some(command) = command {
                app.run(command, json!({})).unwrap();
            }

            app.session.cook();
            remember_initial_image(&mut app);
            app.run("graph.select", json!({"ids":[output]})).unwrap();

            assert_eq!(json!(app.session.view2d.node), *expected);
            assert_eq!(json!(app.session.view2d_target().unwrap().0), *expected);
            app.run("graph.select", json!({"ids":[expected]})).unwrap();
        }
    }

    #[test]
    fn closing_information_through_control_resets_pause_and_keeps_the_sample() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        app.run("view.2d", json!({"information":true,"sampler":[0.25,0.75]})).unwrap();
        fired(&mut app, "view2d.sampler");
        assert!(app.view2d.sampler_paused);

        for enabled in [false, true] {
            crate::control::handle(&mut app, &ctx, "command.run", &json!({"id":"view.2d","params":{"information":enabled}}));
            assert_eq!(app.session.view2d.information, enabled);
        }

        assert!(!app.view2d.sampler_paused);
        assert_eq!(app.session.view2d.sampler, Some([0.25, 0.75]));
    }

    #[test]
    fn initial_preview_keeps_a_description_draft_cancellable() {
        use craft_behavior::value::{CancelReason, EditEvent, EditEvents, GestureId, Mixed};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        graph.size = [4; 2];
        let source = graph.add_node("uniform", [0.0; 2]);
        let original = graph.attributes.description.clone();
        app.session.selection = vec![source];
        let target = materialcraft_engine::GraphTarget::active(&app.session);
        let params = |text: &String| json!({"document":target.document, "graph":target.graph, "description":text});
        let gesture = GestureId::new(1);
        let mut events = EditEvents::new();
        events.push(EditEvent::begin(gesture, Mixed::Same(original.clone()), "Description".into(), None));
        events.push(EditEvent::update(gesture, "Draft".to_owned()));
        crate::edit_commit::commit_only(&mut app, &events, "graph.attributes", params);
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();

        app.session.cook();
        assert!(Shown::current(&app).is_some());

        app.step(&ctx);

        assert_eq!(app.session.graph().unwrap().attributes.description, original);
        assert!(app.pending_text.is_some());

        let mut cancel = EditEvents::new();
        cancel.push(EditEvent::cancel(gesture, CancelReason::Escape, Some(Mixed::Same(original.clone()))));
        crate::edit_commit::commit_only(&mut app, &cancel, "graph.attributes", params);
        app.step(&ctx);

        assert!(app.pending_text.is_none());
        assert_eq!(app.session.graph().unwrap().attributes.description, original);
        assert_eq!(app.session.view2d.node, Some(source));
    }

    #[test]
    fn information_tracks_only_the_canvas_while_the_sampler_stays_put() {
        use materialcraft_engine::eval::NodeOutput;
        use materialcraft_engine::image::{Image, Kind};

        #[cfg(not(target_arch = "wasm32"))]
        let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        graph.size = [4; 2];
        let source = graph.add_node("uniform", [0.0; 2]);
        app.run("view.2d", json!({"node": source, "information": true, "tiled": true, "sampler": [0.5, 0.5]})).unwrap();
        app.session.cook();
        let image = Image::generate(16, 16, Kind::Color, |x, y| [x as f32 / 16.0, y as f32 / 16.0, 1.0 - x as f32 / 16.0, 1.0]);
        app.session.cooked.nodes.get_mut(&source).unwrap().outputs = std::sync::Arc::new(vec![NodeOutput::Image(image)]);

        let prefs = app.ui.prefs.clone();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1600.0, 1100.0))
            .with_render_cursor(false)
            .with_context_setup(move |ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&prefs)));
            })
            .build_ui_state(|ui, app: &mut MaterialCraftApp| crate::docking::show(app, ui), app);
        harness.run_steps(5);

        let canvas = harness.state().view2d.viewport;
        let offset = egui::vec2(canvas.height() / 4.0, 0.0);
        let pointer = |harness: &Harness<'_, MaterialCraftApp>| harness.get_by_label("The pixel under the pointer").value().unwrap();
        let sample = |harness: &Harness<'_, MaterialCraftApp>| harness.get_by_label("The pixel under the color sampler").value().unwrap();
        let pinned = sample(&harness);

        harness.hover_at(canvas.center() - offset);
        harness.run_steps(3);

        let left = pointer(&harness);
        let left_x = harness.state().view2d.hover.unwrap()[0];
        assert_ne!(left, pinned);

        fired(harness.state_mut(), "view2d.sampler");
        harness.hover_at(canvas.center() + offset);
        harness.run_steps(3);

        let right = pointer(&harness);
        assert_ne!(right, left);
        assert!(harness.state().view2d.hover.unwrap()[0] > left_x);
        assert_eq!(sample(&harness), pinned);

        harness.get_by_label("Remove the color sampler").hover();
        harness.run_steps(3);

        assert_eq!(pointer(&harness), right);

        if let Some(dir) = std::env::var_os("MC_SNAPSHOT_DIR") {
            let dir = std::path::Path::new(&dir);
            harness.state_mut().ui.dock.hovered = Some(crate::docking::Panel::Information);
            harness.state_mut().ui.dock.toggle_maximized();
            harness.event(egui::Event::PointerGone);

            for (name, size) in [("wide", egui::vec2(640.0, 290.0)), ("narrow", egui::vec2(320.0, 490.0))] {
                harness.set_size(size);
                harness.run_steps(5);

                std::fs::write(dir.join(format!("image-information-{name}.txt")), format!("{:#?}", harness.root())).unwrap();
                harness.render().unwrap().save(dir.join(format!("image-information-{name}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn detached_panels_follow_a_pinned_source_without_drawing_a_canvas() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        graph.size = [4; 2];
        let source = graph.add_node("uniform", [0.0; 2]);
        app.session.selection = vec![source];
        app.session.cook();
        assert!(toggle_pin(&mut app));
        app.run("file.new", json!({"name":"Other","template":"empty"})).unwrap();
        app.run("view.2d", json!({"histogram":true, "sampler":[0.5,0.5]})).unwrap();

        let mut harness = Harness::builder()
            .with_size(egui::vec2(260.0, 520.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    if app.session.view2d.histogram {
                        show_histogram(app, ui);
                    } else {
                        show_information(app, ui);
                    }
                },
                app,
            );
        harness.run();

        let plot = harness.get_by_label("Histogram plot").rect();
        assert!(plot.bottom() <= harness.get_by_label("Histogram channel").rect().top());

        harness.state_mut().run("view.2d", json!({"histogram":false, "information":true})).unwrap();
        harness.run();

        let swatch = harness.get_by_label("The pixel under the color sampler").rect();
        let remove = harness.get_by_label("Remove the color sampler").rect();
        assert!(remove.left() > swatch.right() && remove.top() < swatch.bottom(), "{remove:?} beside {swatch:?}");

        // In a narrow panel each group starts a new line under the previous group
        let line = |key: &str| harness.query_by_label_contains(key).unwrap().rect();
        let (red, hue, x) = (line("R: "), line("H: "), line("X: "));
        assert!(hue.top() > line("A: ").bottom() && x.top() > line("V: ").bottom());
        assert!(red.x_range().contains(hue.left()) && red.x_range().contains(x.left()));

        // The divider spans the empty space below the values
        fn divides(shape: &egui::Shape, gap: egui::Rect) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|child| divides(child, gap)),
                egui::Shape::PaintChunk(shapes) => shapes.iter().any(|clipped| divides(&clipped.shape, gap)),
                egui::Shape::Rect(rectangle) => {
                    rectangle.fill.a() > 0
                        && rectangle.rect.left() > gap.left()
                        && rectangle.rect.right() < gap.right()
                        && rectangle.rect.top() <= gap.top()
                        && rectangle.rect.bottom() >= gap.bottom()
                }
                _ => false,
            }
        }

        let panel = harness.get_by_label("Information").rect();
        let gap = egui::Rect::from_x_y_ranges(swatch.right()..=red.left(), panel.y_range());
        assert!(harness.output().shapes.iter().any(|clipped| divides(&clipped.shape, gap)), "missing divider in {gap:?}");

        harness.get_by_label("Remove the color sampler").click();
        harness.run();

        assert!(harness.state().session.view2d.sampler.is_none());

        assert!(!toggle_pin(harness.state_mut()));
        harness.run();

        assert!(harness.query_by_label("Select a node with an image output in the graph").is_some());
    }
}
