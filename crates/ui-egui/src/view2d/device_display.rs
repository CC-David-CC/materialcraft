//! The 2D view's picture of a resident image, drawn on the window's own device and sampled by the window as a native
//! texture: plain viewing reads nothing back to the host.

use std::sync::{Arc, Weak};

use eframe::egui_wgpu::{Renderer, wgpu};
use egui::mutex::RwLock;
use materialcraft_engine::image::{Image, ImageBacking};
use materialcraft_engine::nodes::atomic::{MaterialImage, MaterialPlane};
use materialcraft_render::image_display::{DisplaySettings, ImageDisplay, MOST_BOX_FACTOR};

mod sampling;
use sampling::Sampling;

/// How far from a whole number a device zoom may be and still count as one, as the canvas's raster display rules
const WHOLE_ZOOM: f32 = 1e-3;

/// The window's device, its renderer and the picture it samples
pub(crate) struct DeviceDisplay {
    device: wgpu::Device,
    renderer: Arc<RwLock<Renderer>>,
    images: ImageDisplay,
    /// The registered texture and its sampling: whether it magnifies texels sharply and repeats past its edges
    texture: Option<(egui::TextureId, Sampling)>,
    /// A failed upload declines only the composite that required it
    declined: Option<(Weak<dyn MaterialPlane>, Option<ImageBacking>)>,
}

impl DeviceDisplay {
    /// The display on the device the window renders with; the cook's resident images live on the same device
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, renderer: Arc<RwLock<Renderer>>, health: materialcraft_render::DeviceHealth) -> Option<Self> {
        let images = ImageDisplay::new(device, queue, health)?;

        Some(Self { device: device.clone(), renderer, images, texture: None, declined: None })
    }

    /// The device can draw the plane with the active background
    pub(super) fn shows(&self, image: &MaterialImage, background: Option<&Image>) -> bool {
        self.images.shows(image)
            && !self.declined.as_ref().is_some_and(|(plane, held)| plane.ptr_eq(&Arc::downgrade(&image.plane)) && *held == background.map(Image::backing))
    }

    /// The window's texture of `image` as `settings` show it, for a picture laid out over `laid_out` device pixels.
    /// The picture keeps a texel per device pixel at least, averaging larger blocks only while the view is zoomed
    /// out. A `wrap` texture repeats past its edges, so one quad tiles the whole view and the copies blend across
    /// their seams. `None` declines the image for the host path from the next pass on.
    pub(super) fn picture(
        &mut self,
        image: &MaterialImage,
        extent: [u32; 2],
        settings: DisplaySettings,
        background: Option<&Image>,
        laid_out: [f32; 2],
        wrap: bool,
    ) -> Option<egui::TextureId> {
        let mut factor = reduction(extent, laid_out);

        // Whole blocks keep the repeat period equal to one image
        while wrap && factor > 1 && extent.iter().any(|side| !side.is_multiple_of(factor)) {
            factor /= 2;
        }

        let settings = DisplaySettings { factor, ..settings };
        let Some(drawn) = self.images.draw_resized(image, extent, settings, background) else {
            let active = background.filter(|_| settings.background_mix > 0);
            self.declined = Some((Arc::downgrade(&image.plane), active.map(Image::backing)));
            return None;
        };

        let sampling = Sampling { sharp: sharp(drawn.factor, drawn.size, laid_out), wrap };
        let address = if wrap { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
        let sampler = wgpu::SamplerDescriptor {
            label: Some("2D view picture"),
            address_mode_u: address,
            address_mode_v: address,
            mag_filter: if sampling.sharp { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear },
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        };

        match self.texture {
            Some((texture, held)) if !drawn.reallocated && held == sampling => Some(texture),
            Some((texture, _)) => {
                self.renderer.write().update_egui_texture_from_wgpu_texture_with_sampler_options(&self.device, drawn.view, sampler, texture);
                self.texture = Some((texture, sampling));
                Some(texture)
            }
            None => {
                let texture = self.renderer.write().register_native_texture_with_sampler_options(&self.device, drawn.view, sampler);
                self.texture = Some((texture, sampling));
                Some(texture)
            }
        }
    }

    /// Frees the picture and its texture while the view shows nothing or shows a host image
    pub(super) fn release(&mut self) {
        self.images.release();
        if let Some((texture, _)) = self.texture.take() {
            self.renderer.write().free_texture(&texture);
        }
    }

    /// The texture registered last, without drawing anything
    pub(super) fn held(&self) -> Option<egui::TextureId> {
        self.texture.map(|(texture, _)| texture)
    }

    /// The display holds a picture the view no longer shows
    pub(super) fn holds_picture(&self) -> bool {
        self.texture.is_some()
    }
}

impl Drop for DeviceDisplay {
    fn drop(&mut self) {
        self.release();
    }
}

/// Source pixels per picture texel for an image of `size` laid out over `laid_out` device pixels: the largest power of
/// two that still leaves a texel per device pixel along both axes, and 1 for a picture shown at least at full size.
fn reduction(size: [u32; 2], laid_out: [f32; 2]) -> u32 {
    let per_pixel = (0..2).map(|axis| size[axis] as f32 / laid_out[axis]).fold(f32::INFINITY, f32::min);
    if !(per_pixel.is_finite() && per_pixel >= 2.0) {
        return 1;
    }

    1 << (per_pixel.log2().floor() as u32).min(MOST_BOX_FACTOR.ilog2())
}

/// A full-resolution picture is magnified sharply unless nearest sampling would draw some rows or columns twice and
/// others once: between one and two device pixels per texel, off a whole number. A reduced one is always filtered.
fn sharp(factor: u32, texels: [u32; 2], laid_out: [f32; 2]) -> bool {
    let steps = |axis: usize| {
        let zoom = laid_out[axis] / texels[axis].max(1) as f32;
        zoom > 1.0 && zoom < 2.0 && (zoom - zoom.round()).abs() >= WHOLE_ZOOM
    };
    factor == 1 && !steps(0) && !steps(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_gpu_device::{Preference, Request};
    use craft_ui::canvas::{PixelRect, RasterSource};
    use craft_ui::primitives::Revision;
    use egui::{Color32, ColorImage};
    use materialcraft_engine::View2d;
    use materialcraft_engine::core::OutputFormat;
    use materialcraft_engine::image::Kind;

    use crate::view2d::image_source::{Backdrop, ImageSource};

    /// A gray and a color plane resident on one compute device, the image display of that device and the window's
    /// renderer on it; `None` without an admitted adapter
    fn resident() -> Option<([Arc<MaterialImage>; 2], ImageDisplay, DeviceDisplay)> {
        let instance = craft_gpu_device::native_instance().ok()?;
        let opened = craft_gpu_device::open(&instance, None, &Preference::Auto, &Request::default()).ok()?;
        if !opened.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
            return None;
        }

        // The display only needs resident buffers, independent of the material cooker
        let size = [512, 512];
        let code = |n: u32| (n % 65536) as f32 / 65535.0;
        let gray = Image::generate(size[0], size[1], Kind::Gray, |x, y| {
            let value = code(x * 521 + y * 389);
            [value, value, value, 1.0]
        });
        let color = Image::generate(size[0], size[1], Kind::Color, |x, y| {
            let alpha = if x % 5 == 0 { 1.0 } else { code(x * 263 + y * 977) };
            [code(x * 271 + y * 1189), code(x * 37), code(y * 613), alpha]
        });
        let images = [gray, color].map(|image| {
            let plane = materialcraft_render::resident_test_plane(&opened.device, &opened.queue, opened.health.clone(), &image);
            Arc::new(MaterialImage::new(size, image.kind(), OutputFormat::U16, plane, || None))
        });
        let display = ImageDisplay::new(&opened.device, &opened.queue, opened.health.clone()).expect("a compute adapter writes storage textures");
        let renderer = Arc::new(RwLock::new(Renderer::new(&opened.device, wgpu::TextureFormat::Rgba8Unorm, Default::default())));
        let window = DeviceDisplay::new(&opened.device, &opened.queue, renderer, opened.health.clone()).expect("a compute adapter writes storage textures");
        Some((images, display, window))
    }

    #[test]
    fn a_resident_image_is_drawn_on_the_device_as_the_host_path_draws_it_without_a_readback() {
        let Some((_adapter, (images, mut display, _))) = crate::native_adapter_test(resident) else { return };
        let background = Image::generate(3, 5, Kind::Color, |x, y| [x as f32 / 2.0, y as f32 / 4.0, 0.3, if x == 1 { 0.4 } else { 1.0 }]);
        let views = [
            View2d::default(),
            View2d { srgb: false, ..View2d::default() },
            View2d { channel: "a".into(), ..View2d::default() },
            View2d { channel: "g".into(), srgb: false, ..View2d::default() },
            View2d { premultiplied: true, ..View2d::default() },
            View2d { checkerboard: true, ..View2d::default() },
            View2d { checkerboard: false, ..View2d::default() },
        ];

        for image in &images {
            // Reading the plane directly leaves the host cache empty
            let host = image.plane.download().unwrap();
            for view in &views {
                let all_channels = image.kind == Kind::Color && view.channel == "rgba";
                let black_backdrop = all_channels && !view.checkerboard;
                let pixels = crate::view2d::display::display_pixels(&host, view);
                for factor in [1, 4] {
                    let settings = DisplaySettings {
                        channel: crate::view2d::display::isolated_channel(&view.channel).map(|channel| channel as u32),
                        srgb: view.srgb,
                        premultiplied: view.premultiplied,
                        black_backdrop,
                        background_mix: 500,
                        factor,
                    };
                    let drawn = display.draw(image, settings, Some(&background)).unwrap();

                    assert_eq!(drawn.factor, factor);

                    let (texels, size) = display.read_rgba8().unwrap();

                    let backdrop = if black_backdrop { Backdrop::Black } else { Backdrop::Clear };
                    let mix = crate::view2d::background_mix::BackgroundMix::new(Arc::new(background.clone()), settings.background_mix, black_backdrop);
                    let source = ImageSource::new(image.size, &pixels, view.premultiplied, backdrop, Revision::new(1)).mixed_with(Some(&mix));
                    let mut expected = ColorImage::filled([size[0] as usize, size[1] as usize], Color32::TRANSPARENT);
                    source.read(PixelRect::of_size(source.size()), factor, &mut expected);
                    let worst = expected.pixels.iter().flat_map(|pixel| pixel.to_array()).zip(&texels).map(|(host, device)| host.abs_diff(*device)).max();

                    assert!(worst.is_some_and(|worst| worst <= 1), "{:?} {view:?} at {factor}: {worst:?}", image.kind);
                }
            }
        }

        for image in &images {
            assert!(image.ready_host().is_none() && image.take_download_bytes() == 0, "viewing read the image back");
        }
    }

    /// A headless app whose 2D view shows a node whose cooked output is `image`, with `window` drawing on the device
    fn showing(image: &Arc<MaterialImage>, window: DeviceDisplay) -> crate::MaterialCraftApp {
        use materialcraft_engine::core::{Graph, Package};
        use materialcraft_engine::eval::NodeOutput;

        let mut graph = Graph::new("Resident");
        let source = graph.add_node("uniform", [0.0; 2]);
        let mut package = Package::new("Resident");
        package.graphs.push(graph);
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.view2d.node = Some(source);
        app.session.cook();
        app.session.cooked.nodes.get_mut(&source).unwrap().outputs = Arc::new(vec![NodeOutput::Device(Arc::clone(image))]);
        app.view2d.gpu = Some(window);
        app
    }

    #[test]
    fn background_upload_refusal_applies_only_to_that_composite() {
        use crate::view2d::shown::Shown;
        use crate::view2d::shown_image::ShownImage;

        let Some((_adapter, ([gray, _], _, window))) = crate::native_adapter_test(resident) else { return };
        let mut app = showing(&gray, window);
        let settings = DisplaySettings { channel: None, srgb: true, premultiplied: false, black_backdrop: false, background_mix: 500, factor: 1 };

        // One row beyond the ordinary 128 MiB RGBA binding ceiling
        let width = materialcraft_engine::image::MAX_SIDE;
        let height = width / 2 + 1;
        let codes = vec![0; (width * height) as usize];
        let oversized = Arc::new(Image::from_unorm8(width, height, Kind::Gray, codes, &Default::default()).unwrap());
        app.session.view2d.background = Some("generated".into());
        app.view2d.background = Some(("generated".into(), Some(oversized.clone())));

        let refused = app.view2d.gpu.as_mut().unwrap().picture(&gray, gray.size, settings, Some(&oversized), [512.0; 2], false);

        assert!(refused.is_none());
        assert!(Shown::current(&app).is_none(), "wait for host pixels while the upload cannot fit");

        app.run("view.2d", serde_json::json!({"backgroundMix": 0.0})).unwrap();
        assert!(matches!(Shown::current(&app).map(|shown| shown.image), Some(ShownImage::Device(_))), "zero mix needs no upload");

        app.run("view.2d", serde_json::json!({"backgroundMix": 0.5})).unwrap();
        let replacement = Arc::new(Image::filled(8, 8, Kind::Color, [1.0; 4]));
        app.view2d.background = Some(("generated".into(), Some(replacement.clone())));

        assert!(matches!(Shown::current(&app).unwrap().image, ShownImage::Device(_)));
        assert!(app.view2d.gpu.as_mut().unwrap().picture(&gray, gray.size, settings, Some(&replacement), [512.0; 2], false).is_some());
        assert!(gray.ready_host().is_none());

        app.view2d.background = Some(("generated".into(), Some(oversized)));
        app.run("view.2d", serde_json::json!({"background": null})).unwrap();

        assert!(matches!(Shown::current(&app).unwrap().image, ShownImage::Device(_)));
    }

    #[test]
    fn a_resident_node_is_shown_from_the_device_without_reading_it_back() {
        use crate::view2d::shown::Shown;
        use crate::view2d::shown_image::ShownImage;

        let Some((_adapter, ([gray, _], _, window))) = crate::native_adapter_test(resident) else { return };
        let mut app = showing(&gray, window);

        Shown::request_host(&mut app, &egui::Context::default());
        let shown = Shown::current(&app).unwrap();

        assert!(matches!(&shown.image, ShownImage::Device(image) if Arc::ptr_eq(image, &gray)));
        assert_eq!(shown.size, gray.size);

        // Overlapping requests may share a read after the first one starts
        let owners_before_read = Arc::strong_count(&gray);
        let (sender, answered) = std::sync::mpsc::channel();

        assert!(gray.request_host(move || sender.send(()).unwrap()), "showing the node asked for its host pixels");
        assert!(answered.recv().is_ok());

        // The worker wakes us before dropping its image, so keep the adapter guard until it lets go
        while Arc::strong_count(&gray) > owners_before_read {
            std::thread::yield_now();
        }

        assert!(gray.ready_host().is_some());
    }

    #[test]
    fn copy_screenshot_and_save_read_a_device_picture_back_as_the_host_path_shows_it() {
        use crate::view2d::shown::Shown;

        let Some((_adapter, ([_, color], _, window))) = crate::native_adapter_test(resident) else { return };
        let mut app = showing(&color, window);
        let shown = Shown::current(&app).unwrap();
        let revision = crate::view2d::viewport::revision(&shown, &app.session.view2d, app.view2d.background_generation);

        assert!(crate::view2d::viewport::display_source(&mut app, &shown, revision).is_none(), "the device draws the image");

        let expected = crate::view2d::display::display_pixels(&color.plane.download().unwrap(), &app.session.view2d);

        let (width, height, copied, _) = crate::view2d::copy_snapshot(&app).unwrap().and_then(|snapshot| snapshot.into_image()).unwrap();
        assert_eq!([width, height], color.size);
        assert!(*copied == expected, "Copy reads the picture back as the host path draws it");

        let (_, _, screenshot) = app.view2d.screenshot_pixels().unwrap();
        assert!(*screenshot == expected, "a screenshot reads the picture back as the host path draws it");

        let saved = shown.image.materialized().unwrap();
        assert!(crate::view2d::display::display_pixels(&saved, &app.session.view2d) == expected, "Save writes the image the view shows");
    }

    #[test]
    fn showing_a_host_image_frees_the_device_picture() {
        use crate::view2d::shown::Shown;
        use crate::view2d::shown_image::ShownImage;
        use materialcraft_engine::core::NodeId;

        let Some((_adapter, ([gray, _], _, mut window))) = crate::native_adapter_test(resident) else { return };
        let settings = DisplaySettings { channel: None, srgb: true, premultiplied: false, black_backdrop: false, background_mix: 0, factor: 1 };
        window.picture(&gray, gray.size, settings, None, [512.0, 512.0], false).unwrap();
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.view2d.gpu = Some(window);

        let host = Image::filled(2, 2, Kind::Color, [0.5; 4]);
        let shown = Shown { node: NodeId(0), image: ShownImage::Host(host), size: [2; 2], key: 1, levels: None, bits: "32", refining_to: None, draft: false };
        let revision = crate::view2d::viewport::revision(&shown, &app.session.view2d, app.view2d.background_generation);

        assert!(crate::view2d::viewport::display_source(&mut app, &shown, revision).is_some());

        assert!(app.view2d.gpu.as_ref().is_some_and(|gpu| !gpu.holds_picture()), "the device picture outlived the image it showed");
    }

    #[test]
    fn a_tiled_device_picture_fills_the_whole_view_past_the_copy_limit() {
        use crate::state::ImageCamera;

        let Some((_adapter, ([gray, _], _, window))) = crate::native_adapter_test(resident) else { return };
        let mut app = showing(&gray, window);
        app.session.view2d.tiled = true;

        // At minimum zoom more than 31 copies fit across the view
        app.ui.image_camera = ImageCamera { center: [256.0; 2], zoom: 0.02, fit: false };
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 640.0))
            .with_context_setup(|ctx| {
                crate::MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(|ui, app: &mut crate::MaterialCraftApp| crate::view2d::show(app, ui), app);
        harness.run_steps(3);

        let gpu = harness.state().view2d.gpu.as_ref().expect("the window's device display");
        let (texture, sampling) = gpu.texture.expect("the device drew the picture");

        assert!(sampling.wrap, "a tiled picture repeats past its edges");
        fn meshes(shape: &egui::Shape, texture: egui::TextureId, found: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| meshes(shape, texture, found)),
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => found.push(mesh.calc_bounds()),
                _ => {}
            }
        }
        let mut drawn = Vec::new();
        let mut clip = egui::Rect::NOTHING;
        for clipped in &harness.output().shapes {
            let before = drawn.len();
            meshes(&clipped.shape, texture, &mut drawn);
            if drawn.len() > before {
                clip = clip.union(clipped.clip_rect);
            }
        }
        let covered = drawn.iter().fold(egui::Rect::NOTHING, |all, rect| all.union(*rect));

        assert!(clip.is_positive() && covered.contains_rect(clip.shrink(0.5)), "the copies cover {covered:?} of the view {clip:?}");
    }

    #[test]
    fn the_window_reuses_the_texture_registration_across_picture_changes() {
        let Some((_adapter, ([gray, color], _, mut window))) = crate::native_adapter_test(resident) else { return };
        let settings = DisplaySettings { channel: None, srgb: true, premultiplied: false, black_backdrop: false, background_mix: 0, factor: 1 };

        assert!(window.shows(&gray, None));

        let first = window.picture(&gray, gray.size, settings, None, [512.0, 512.0], false).unwrap();
        assert_eq!(window.picture(&gray, gray.size, settings, None, [512.0, 512.0], false), Some(first), "an unchanged picture keeps its registration");
        assert_eq!(window.picture(&color, color.size, settings, None, [128.0, 64.0], false), Some(first), "another picture reuses the registration");

        window.release();
        assert!(!window.holds_picture());
        assert!(gray.ready_host().is_none() && color.ready_host().is_none());
    }

    #[test]
    fn a_zoomed_out_picture_averages_blocks_but_keeps_a_texel_per_screen_pixel() {
        let size = [4096, 2048];
        assert_eq!(reduction(size, [4096.0, 2048.0]), 1);
        assert_eq!(reduction(size, [8192.0, 4096.0]), 1, "a magnified picture keeps every pixel");
        for laid_out in [[1000.0, 1000.0], [300.0, 500.0]] {
            let factor = reduction(size, laid_out);
            assert!(factor > 1 && factor.is_power_of_two(), "{laid_out:?}");
            assert!((0..2).all(|axis| (size[axis] / factor) as f32 >= laid_out[axis]), "{laid_out:?} at {factor}");
        }
        assert!(reduction(size, [1.0, 1.0]) <= MOST_BOX_FACTOR, "a far view does not average huge blocks");
        assert_eq!(reduction(size, [0.0, 0.0]), 1, "a picture with no extent on screen is not reduced");
    }

    #[test]
    fn whole_and_double_zooms_stay_sharp_and_in_between_zooms_filter() {
        assert!(sharp(1, [100, 100], [100.0, 100.0]));
        assert!(sharp(1, [100, 100], [300.0, 300.0]));
        assert!(!sharp(1, [100, 100], [150.0, 100.0]));
        assert!(!sharp(2, [100, 100], [100.0, 100.0]), "averaged texels are always filtered");
    }
}
