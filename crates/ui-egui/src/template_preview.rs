#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, OnceLock};

use craft_host::queue::Cancel;
use craft_ui::primitives::{LoadFailure, LoadedPicture, Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft_ui::shell::ThumbKey;
use egui::ColorImage;
use materialcraft_engine::core::{Graph, Package};
use materialcraft_render::Maps;

#[path = "template_preview/studio.rs"]
mod studio;
use studio::Studio;

#[cfg(not(target_arch = "wasm32"))]
use super::{preview_cache_settings::PreviewCacheSettings, preview_disk_cache::PreviewDiskCache};

const TEMPLATE_COOK_LOG2_SIDE: u32 = 7;
pub(super) const PREVIEW_SIDE: u32 = 96;

/// Generated from the native graphs. Loading a small PNG in memory allows
/// Home and New to draw the actual material even during a foreground cook.
pub(super) fn bundled(id: &str) -> Option<&'static [u8]> {
    macro_rules! previews {
        ($($name:literal),* $(,)?) => {
            match id {
                $($name => Some(include_bytes!(concat!("../../../assets/recipe-previews/", $name, ".png"))),)*
                _ => None,
            }
        };
    }
    previews!(
        "layered",
        "layered_direction",
        "layered_coat",
        "layered_scatter",
        "layered_fibers",
        "layered_full",
        "standard",
        "directional",
        "coat",
        "scatter",
        "sheen",
        "full",
        "panorama",
        "convolution",
        "loop",
        "lattice",
        "noise",
        "specular",
        "highlight",
        "interchange"
    )
}

fn bundled_picture(id: &str, side: u32) -> Option<ColorImage> {
    let image = image::load_from_memory(bundled(id)?).ok()?;
    let rgba = if side < PREVIEW_SIDE { image.thumbnail(side, side) } else { image }.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

// Built-in templates never change within a run
pub(super) const TEMPLATE_REVISION: Revision = Revision::new(0);

/// One draw of the material cards on Home or New Graph.
#[derive(Clone, Default)]
pub(crate) struct TemplatePreview {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) studio: Arc<OnceLock<Studio>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) persistence: Option<PreviewCacheSettings>,
}

impl ThumbSource<ThumbKey> for TemplatePreview {
    fn revision(&self, _key: &ThumbKey, _request: &ThumbRequest) -> Revision {
        TEMPLATE_REVISION
    }

    fn render(&self, key: &ThumbKey, request: &ThumbRequest) -> ThumbRender {
        match key {
            ThumbKey::Template(id) if materialcraft_engine::samples::starter(id).is_some_and(|card| card.aspect.is_some()) => {
                if let Some(image) = bundled_picture(id, request.side) {
                    return ThumbRender::Ready(image);
                }
                let (id, side) = (id.clone(), request.side);
                let source = self.clone();
                ThumbRender::Later(Box::new(move |cancel| source.picture(&id, side, cancel)))
            }
            _ => ThumbRender::Blank,
        }
    }
}

impl TemplatePreview {
    fn picture(&self, id: &str, side: u32, cancel: &Cancel) -> Result<LoadedPicture, LoadFailure> {
        if cancel.is_cancelled() {
            return Err(LoadFailure::Missing);
        }

        let package = materialcraft_engine::samples::template_package(id, "t", TEMPLATE_COOK_LOG2_SIDE).map_err(|_| LoadFailure::Missing)?;
        self.package_picture(package, side, cancel)
    }

    fn package_picture(&self, package: Package, side: u32, cancel: &Cancel) -> Result<LoadedPicture, LoadFailure> {
        let height = picture_height(package.graphs.first().ok_or(LoadFailure::Missing)?, side);
        #[cfg(not(target_arch = "wasm32"))]
        let rgba = {
            // The disk cache accepts square images only.
            let disk = self.persistence.clone().filter(|_| height == side).and_then(PreviewDiskCache::configured);
            template_pixels(disk, package, side, cancel, |package| self.render_template(package, side, cancel))
        };
        #[cfg(target_arch = "wasm32")]
        let rgba = self.render_template(package, side, cancel);

        let rgba = rgba.ok_or(LoadFailure::Missing)?;
        Ok(LoadedPicture::Image(ColorImage::from_rgba_unmultiplied([side as usize, height as usize], &rgba)))
    }

    fn render_template(&self, package: Package, side: u32, cancel: &Cancel) -> Option<Vec<u8>> {
        if cancel.is_cancelled() {
            return None;
        }

        // Cached, standalone and bundled cards all use the same map pixels.
        let graph = package.graphs.first()?;
        if matches!(graph.attributes.graph_type.as_str(), "light" | "texture_generator" | "filter") {
            let output = graph.nodes.iter().find(|node| node.def == "output")?.id;
            let height = picture_height(graph, side);
            let mut session = materialcraft_engine::Session::new(package);
            let image = session.cook().image(output, 0)?;
            return (!cancel.is_cancelled()).then(|| crate::graph_pixels::rgba8(&image.resize(side, height, true), image.is_gray()));
        }

        // Only the first disk miss builds the studio, which drops with the last job
        #[cfg(not(target_arch = "wasm32"))]
        let studio = self.studio.get_or_init(Studio::default);
        #[cfg(target_arch = "wasm32")]
        let studio = &Studio::default();
        let mut session = materialcraft_engine::Session::new(package);
        session.cook();
        let maps = Maps::from_usages(session.material_maps());
        let luminance = session.material_preview.scalar_values(&session).luminance().unwrap_or(1.0);
        studio.render(&maps, luminance, side, cancel)
    }
}

fn picture_height(graph: &Graph, side: u32) -> u32 {
    if graph.attributes.graph_type == "light" { (side / 2).max(1) } else { side }
}

#[cfg(not(target_arch = "wasm32"))]
fn template_pixels(
    disk: Option<PreviewDiskCache>,
    package: Package,
    side: u32,
    cancel: &Cancel,
    render: impl FnOnce(Package) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    use sha2::{Digest, Sha256};

    if let Some(disk) = disk.filter(PreviewDiskCache::enabled) {
        let mut hash = Sha256::new();

        // A helper edit can change the image without changing the root's nodes.
        hash.update(b"materialcraft-template-studio-sphere-v5");
        let mut graphs = package.graphs.iter().chain(package.dependencies.values().flat_map(|source| &source.graphs));
        if graphs.all(|graph| materialcraft_engine::eval::write_graph_cook_content(graph, &mut hash).is_ok()) {
            return disk.get_or_render(hash.finalize().into(), side, cancel, || render(package));
        }
    }

    render(package)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "template_preview.test.rs"]
mod tests;
