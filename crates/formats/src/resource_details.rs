//! Metadata for the selected asset. The result never retains decoded pixels or geometry.
use crate::{FormatError, ResourceKind, Result, resource_kind};
use materialcraft_core::Resource;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum ResourceDetails {
    Image { width: u32, height: u32, format: &'static str, mode: &'static str },
    Mesh { vertices: usize, triangles: usize, uvs: usize, parts: Vec<String>, materials: Vec<String> },
    Other,
}

pub fn resource_details(resource: &Resource) -> Result<ResourceDetails> {
    let bytes = resource.bytes.as_slice();
    match resource_kind(&resource.file) {
        ResourceKind::Mesh => {
            let mesh = crate::mesh::load_mesh(&resource.file, bytes)?;
            Ok(ResourceDetails::Mesh {
                vertices: mesh.vertex_count(),
                triangles: mesh.triangle_count(),
                uvs: mesh.uvs.len(),
                parts: mesh.submeshes.into_iter().map(|part| part.name).collect(),
                materials: mesh.materials,
            })
        }
        ResourceKind::Svg => {
            let tree = crate::guard(|| crate::svg::parse(bytes), || FormatError::Image("SVG decoder failed".into()))?;
            let size = tree.size().to_int_size();
            Ok(ResourceDetails::Image { width: size.width(), height: size.height(), format: "Vector graphics", mode: "Color" })
        }
        ResourceKind::Bitmap => bitmap(bytes),
        _ => Ok(ResourceDetails::Other),
    }
}

fn bitmap(bytes: &[u8]) -> Result<ResourceDetails> {
    use craft_image_codecs::{Format, SampleType};
    use materialcraft_core::OutputFormat;
    if craft_image_codecs::detect(bytes) == Some(Format::Png) {
        let (width, height, _) = craft_image_codecs::png_probe::header(bytes).map_err(|e| FormatError::Image(e.to_string()))?;
        // PNG IHDR stores channel depth and color type immediately after both dimensions
        let format = match bytes.get(24) {
            Some(1) => "1 bit per sample",
            Some(2) => "2 bits per sample",
            Some(4) => "4 bits per sample",
            Some(8) => OutputFormat::U8.label(),
            Some(16) => OutputFormat::U16.label(),
            _ => return Err(FormatError::Image("Invalid PNG precision".into())),
        };
        let mode = match bytes.get(25) {
            Some(0 | 4) => "Grayscale",
            Some(3) => "Indexed",
            _ => "Color",
        };
        return Ok(ResourceDetails::Image { width, height, format, mode });
    }

    if bytes.starts_with(b"DDS ") {
        let image = crate::decode(bytes, true)?;
        return Ok(ResourceDetails::Image { width: image.width(), height: image.height(), format: "DDS", mode: "Color" });
    }

    let (_, image, _) = crate::image::read_pixels(bytes)?;
    let (width, height) = image.dimensions();
    let format = match image.sample_type() {
        SampleType::U8 => OutputFormat::U8,
        SampleType::U16 => OutputFormat::U16,
        SampleType::F16 => OutputFormat::F16,
        SampleType::F32 => OutputFormat::F32,
    };
    let mode = if image.layout().is_gray() { "Grayscale" } else { "Color" };
    Ok(ResourceDetails::Image { width, height, format: format.label(), mode })
}
