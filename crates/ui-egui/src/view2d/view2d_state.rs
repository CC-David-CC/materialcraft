use std::sync::{Arc, Weak};

use craft_ui::canvas::{HandTool, NavigationOptions};
use craft_ui::primitives::Revision;
use egui::Pos2;
use materialcraft_engine::View2d;
use materialcraft_engine::core::{Graph, GraphData, NodeId};
use materialcraft_engine::image::Image;
use materialcraft_engine::nodes::atomic::MaterialImage;

use super::histogram::Histogram;
use super::pixel_readout::PixelReadout;
use super::texel_probe::TexelProbe;

/// Width, height and RGBA8 display pixels
type DisplayPixels = (u32, u32, Arc<Vec<u8>>);

/// What the 2D view keeps between frames
pub struct View2dState {
    pub(super) pinned: Option<super::pinned_image::PinnedImage>,
    /// A successful source lookup is valid until the node or graph snapshot changes
    validated_source: Option<(NodeId, Weak<GraphData>)>,
    /// Last image viewport, for the modified right drag gestures
    pub(crate) viewport: egui::Rect,
    /// Longest side of the last painted 2D viewport, in physical screen pixels
    pub(crate) viewport_side: Option<u32>,
    /// RGBA8 backing pixels at the native size of the last displayed source; none while the device draws it
    pub shown: Option<(u32, u32, Arc<Vec<u8>>)>,
    /// The device image the window draws instead, with the settings it was drawn with, for an explicit readback
    pub(super) device_shown: Option<(Arc<MaterialImage>, View2d)>,
    /// Draws resident images on the window's own device; none without a native GPU window
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) gpu: Option<super::device_display::DeviceDisplay>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) suspended_preview: Option<super::suspended_preview::SuspendedPreview>,
    /// Single texels of the shown device image for the Information panel
    pub(super) probe: TexelProbe,
    /// The last pixel each readout showed, keyed by the cooked image and its display size
    pub(super) readouts: [Option<(u64, [u32; 2], PixelReadout)>; 2],
    /// Alpha handling used when the retained pixels were last displayed
    pub shown_premultiplied: bool,
    /// Cooked image and display settings used to populate the displayed pixels
    pub(super) shown_revision: Option<Revision>,
    /// Cooked image, channel and encoding used to create the raw host RGBA buffer
    pub(super) source_revision: Option<Revision>,
    /// Logical dimensions of a resized preview, independent of its backing pixels
    pub(super) provisional_size: Option<[u32; 2]>,
    /// The histogram of the shown image, keyed by the image and the counted channel
    pub(super) histogram: Option<(u64, Histogram)>,
    /// The background image file and the image decoded from it; none when the file could not be shown
    pub(super) background: Option<(String, Option<Arc<Image>>)>,
    /// How many background files were loaded, so the picture follows a file loaded again from the same path
    pub(super) background_generation: u64,
    /// Background and mix used by the previous display pass
    pub(super) shown_background: Option<super::background_mix::BackgroundMix>,
    /// Width and height of the image shown last frame
    pub(super) image_size: Option<[u32; 2]>,
    /// Document, graph and Parent Size on the last painted pass
    pub(super) parent_size: Option<(u64, usize, [u32; 2])>,
    /// The pixel the pointer was last over, from the top-left corner
    pub(super) hover: Option<[u32; 2]>,
    /// Window to repaint when the pixel under the pointer changes
    pub(super) information_viewport: egui::ViewportId,
    /// A user can pan with the primary button without closing Information or losing its sample.
    pub(crate) sampler_paused: bool,
    /// The UV edges of the 3D view's mesh, keyed by the mesh
    pub(super) uv_edges: Option<(String, Arc<Vec<[Pos2; 2]>>)>,
    /// The canvas tool a primary drag pans with while the Information panel is closed; it keeps its drag and glide
    /// between passes, as the tool host asks of the tool's owner.
    pub(super) hand: HandTool,
}

impl View2dState {
    pub(super) fn source_exists(&mut self, graph: &Graph, id: NodeId) -> bool {
        let snapshot = graph.weak_snapshot();
        if self.validated_source.as_ref().is_some_and(|(source, saved)| *source == id && saved.ptr_eq(&snapshot)) {
            return true;
        }

        // An unresolved source must leave the viewer free to pick up a later cook
        if graph.node(id).is_err() {
            return false;
        }

        self.validated_source = Some((id, snapshot));
        true
    }

    /// Materialize the displayed grid only when a caller requests a screenshot.
    pub fn screenshot_pixels(&self) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        self.shown_revision?;
        let (width, height, source) = self.native_pixels()?;
        let source_size = [width, height];
        let size = self.provisional_size.unwrap_or(source_size);

        if let Some(background) = &self.shown_background {
            let pixels = background.pixels(source_size, size, &source, self.shown_premultiplied, true)?;
            return Some((size[0], size[1], Arc::new(pixels)));
        }

        if size == source_size {
            return Some((width, height, source));
        }

        let pixels = super::display::resize_preview(&source, source_size, size);
        Some((size[0], size[1], Arc::new(pixels)))
    }

    /// The display pixels at the shown image's native size. A picture the device draws is read back only now, on this
    /// explicit request
    pub(crate) fn native_pixels(&self) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        if let Some(shown) = &self.shown {
            return Some(shown.clone());
        }

        let (image, view) = self.device_shown.as_ref()?;
        let host = image.host()?;
        Some((host.width(), host.height(), Arc::new(super::display::display_pixels(host, view))))
    }

    /// The display pixels at native size for an explicit copy: `Ok(None)` when the view shows nothing, an error when
    /// the image the device draws cannot be read back
    pub(crate) fn copied_pixels(&self) -> Result<Option<DisplayPixels>, &'static str> {
        match self.native_pixels() {
            Some(pixels) => Ok(Some(pixels)),
            None if self.device_shown.is_some() => Err(crate::i18n::tr("The image could not be read from the GPU")),
            None => Ok(None),
        }
    }

    /// Only a loaded background contributing to this channel needs a device upload
    pub(super) fn active_background(&self, view: &View2d) -> Option<&Arc<Image>> {
        let (path, image) = self.background.as_ref()?;
        if view.background.as_ref() != Some(path) || view.channel != "rgba" || super::viewport::background_share(view) == 0 {
            return None;
        }

        image.as_ref()
    }

    /// The window draws `image` on its own device, so the view needs no host copy to show it
    pub(super) fn device_shows(&self, image: &MaterialImage, view: &View2d) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.gpu.as_ref().is_some_and(|gpu| gpu.shows(image, self.active_background(view).map(Arc::as_ref)));
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (image, view);
            false
        }
    }

    /// Draws resident images of the window's device in the 2D view from now on
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn attach_gpu(&mut self, display: &eframe::egui_wgpu::RenderState, health: materialcraft_render::DeviceHealth) {
        self.gpu = super::device_display::DeviceDisplay::new(&display.device, &display.queue, std::sync::Arc::clone(&display.renderer), health);
    }
}

impl Default for View2dState {
    fn default() -> Self {
        View2dState {
            pinned: None,
            validated_source: None,
            viewport: egui::Rect::NOTHING,
            viewport_side: None,
            shown: None,
            device_shown: None,
            #[cfg(not(target_arch = "wasm32"))]
            suspended_preview: None,
            #[cfg(not(target_arch = "wasm32"))]
            gpu: None,
            probe: TexelProbe::default(),
            readouts: [None; 2],
            shown_premultiplied: false,
            shown_revision: None,
            source_revision: None,
            provisional_size: None,
            histogram: None,
            background: None,
            background_generation: 0,
            shown_background: None,
            image_size: None,
            parent_size: None,
            hover: None,
            information_viewport: egui::ViewportId::ROOT,
            sampler_paused: false,
            uv_edges: None,
            hand: HandTool::new(NavigationOptions::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lost_plane::LostPlane;
    use materialcraft_engine::core::OutputFormat;
    use materialcraft_engine::image::Kind;

    #[test]
    fn copying_a_device_picture_that_cannot_be_read_back_is_an_error() {
        let mut state = View2dState::default();
        assert_eq!(state.copied_pixels(), Ok(None), "nothing shown, nothing to copy");

        let image = MaterialImage::new([4, 4], Kind::Color, OutputFormat::U16, Arc::new(LostPlane), || None);
        state.device_shown = Some((Arc::new(image), View2d::default()));

        assert!(state.copied_pixels().is_err());
    }
}
