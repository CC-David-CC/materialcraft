use serde::Serialize;

/// The same extension rules drive the resource inspector and compatible source choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceKind {
    Bitmap,
    Svg,
    Mesh,
    Font,
    Unknown,
}

pub fn resource_kind(file: &str) -> ResourceKind {
    let extension = file.rsplit_once('.').map_or("", |(_, ext)| ext).to_ascii_lowercase();
    match extension.as_str() {
        ext if crate::BITMAP_EXTENSIONS.contains(&ext) => ResourceKind::Bitmap,
        ext if crate::VECTOR_EXTENSIONS.contains(&ext) => ResourceKind::Svg,
        ext if crate::mesh::MESH_EXTENSIONS.contains(&ext) => ResourceKind::Mesh,
        _ if crate::sbs::is_font(file) => ResourceKind::Font,
        _ => ResourceKind::Unknown,
    }
}

/// Graph icons resolve only against image bytes already owned by their package.
pub fn validate_graph_icon(package: &materialcraft_core::Package, icon: &str) -> crate::Result<()> {
    let resource = package.resource(icon).ok_or_else(|| crate::FormatError::BadPackage(format!("missing graph icon `{icon}`")))?;
    if !matches!(resource_kind(&resource.file), ResourceKind::Bitmap | ResourceKind::Svg) {
        return Err(crate::FormatError::BadPackage(format!("graph icon `{icon}` must be an image")));
    }
    validate_image_replacement(&resource.file, resource.bytes.as_slice())
}

/// A file name alone cannot prove an SVG can be used as vector artwork.
pub fn validate_image_replacement(file: &str, bytes: &[u8]) -> crate::Result<()> {
    if resource_kind(file) == ResourceKind::Svg {
        crate::guard(|| crate::svg::decode(bytes), || crate::FormatError::Image("SVG decoder failed".into()))?;
    } else {
        if crate::image::is_svg(bytes) {
            return Err(crate::FormatError::Image("Choose a bitmap file".into()));
        }
        crate::decode(bytes, false)?;
    }
    Ok(())
}
