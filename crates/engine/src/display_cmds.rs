//! Commands that consume the pixels or mesh captured from the displayed view

use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, bad, has_package};
#[cfg(not(target_arch = "wasm32"))]
use crate::commands::{boolp, strp};
use crate::{DisplaySnapshot, Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "view.3d.saveRender",
            "Save displayed render",
            [],
            None,
            "{path} writes the captured displayed RGBA frame as PNG, or as OpenEXR/TGA when the path ends in .exr/.tga",
            always,
            save_render
        ),
        cmd!("view.3d.exportGeometry", "Export displayed geometry", [], None, "{path} writes the captured displayed mesh as OBJ", always, export_geometry),
        cmd!(
            "view.3d.exportLayers",
            "Export scene with layers...",
            [],
            None,
            "{path, replaceMaterials?} writes OBJ groups with displayed material assignments and a matte MTL library. Graph textures are not baked. Replacing a library requires replaceMaterials: true",
            always,
            export_layers
        ),
        cmd!(
            "view.3d.createResource",
            "Create 3D Resource From Current Scene...",
            [],
            None,
            "{name?} stores the captured displayed mesh, displacement included, as an OBJ resource in the package's Resources folder",
            has_package,
            create_resource
        ),
        cmd!(
            "view.2d.copyImage",
            "Copy displayed image",
            [],
            None,
            "{} returns the captured displayed RGBA image to the UI clipboard handler",
            always,
            copy_image
        ),
    ]
}

fn take(session: &mut Session, command: &str) -> Result<DisplaySnapshot> {
    session.display_snapshot.take().ok_or_else(|| bad(command, "no displayed snapshot was supplied"))
}

fn copy_image(session: &mut Session, _: &J) -> Result<J> {
    const COMMAND: &str = "view.2d.copyImage";
    let snapshot = take(session, COMMAND)?;
    let DisplaySnapshot::Image { width, height, ref pixels, premultiplied } = snapshot else {
        return Err(bad(COMMAND, "a displayed 2D image is required"));
    };
    DisplaySnapshot::valid_rgba(COMMAND, width, height, pixels)?;

    session.display_output = Some(snapshot);
    Ok(json!({"width": width, "height": height, "premultiplied": premultiplied}))
}

/// The image file a render path asks for; PNG when the path has no extension
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderFormat {
    Png,
    OpenExr,
    Tga,
}

#[cfg(not(target_arch = "wasm32"))]
impl RenderFormat {
    fn from_path(command: &str, path: &std::path::Path) -> Result<Self> {
        let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or("png").to_ascii_lowercase();
        match extension.as_str() {
            "png" => Ok(Self::Png),
            "exr" => Ok(Self::OpenExr),
            "tga" => Ok(Self::Tga),
            other => Err(bad(command, format!("unsupported render format `{other}`; save a .png, .exr or .tga file"))),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::OpenExr => "exr",
            Self::Tga => "tga",
        }
    }
}

/// Encode the displayed RGBA8 pixels. PNG keeps the exact display bytes; OpenEXR decodes the
/// display sRGB colour to linear floats (alpha stays linear) and TGA keeps the display bytes.
#[cfg(not(target_arch = "wasm32"))]
fn encode_render(command: &str, format: RenderFormat, width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>> {
    use image::ImageEncoder as _;

    let failed = |error: image::ImageError| bad(command, format!("the render could not be encoded: {error}"));
    match format {
        RenderFormat::Png => {
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png).write_image(pixels, width, height, image::ExtendedColorType::Rgba8).map_err(failed)?;
            Ok(png)
        }
        RenderFormat::Tga => {
            let mut tga = Vec::new();
            image::codecs::tga::TgaEncoder::new(&mut tga).write_image(pixels, width, height, image::ExtendedColorType::Rgba8).map_err(failed)?;
            Ok(tga)
        }
        RenderFormat::OpenExr => {
            let linear = |channel: u8| materialcraft_core::srgb_to_linear(f32::from(channel) / 255.0);
            let mut floats = Vec::with_capacity(pixels.len() * 4);
            for &[red, green, blue, alpha] in pixels.as_chunks::<4>().0 {
                for value in [linear(red), linear(green), linear(blue), f32::from(alpha) / 255.0] {
                    floats.extend_from_slice(&value.to_ne_bytes());
                }
            }
            let mut cursor = std::io::Cursor::new(Vec::new());
            image::codecs::openexr::OpenExrEncoder::new(&mut cursor).write_image(&floats, width, height, image::ExtendedColorType::Rgba32F).map_err(failed)?;
            Ok(cursor.into_inner())
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_render(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.saveRender";
    let snapshot = take(session, COMMAND)?;
    let DisplaySnapshot::Render { width, height, pixels, path } = snapshot else { return Err(bad(COMMAND, "a displayed 3D frame is required")) };
    let path = path
        .or_else(|| strp(parameters, "path").filter(|path| !path.is_empty()).map(std::path::PathBuf::from))
        .ok_or_else(|| bad(COMMAND, "`path` is required"))?;
    let format = RenderFormat::from_path(COMMAND, &path)?;
    DisplaySnapshot::valid_rgba(COMMAND, width, height, &pixels)?;

    let bytes = encode_render(COMMAND, format, width, height, &pixels)?;
    materialcraft_formats::write_atomic(&path, &bytes)?;
    Ok(json!({"path": path.display().to_string(), "width": width, "height": height, "format": format.name()}))
}

#[cfg(target_arch = "wasm32")]
fn save_render(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("view.3d.saveRender", "saving a render by path needs the desktop app"))
}

#[cfg(not(target_arch = "wasm32"))]
fn export_geometry(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.exportGeometry";
    let snapshot = take(session, COMMAND)?;
    let DisplaySnapshot::Geometry { mesh, path } = snapshot else { return Err(bad(COMMAND, "a displayed 3D mesh is required")) };
    let path = path
        .or_else(|| strp(parameters, "path").filter(|path| !path.is_empty()).map(std::path::PathBuf::from))
        .ok_or_else(|| bad(COMMAND, "`path` is required"))?;
    DisplaySnapshot::valid_geometry(COMMAND, &mesh)?;

    let text = materialcraft_formats::mesh::obj_text(&mesh)?;
    materialcraft_formats::write_atomic(&path, text.as_bytes())?;
    Ok(json!({"path": path.display().to_string(), "triangles": mesh.triangle_count()}))
}

#[cfg(not(target_arch = "wasm32"))]
fn export_layers(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.exportLayers";
    let snapshot = take(session, COMMAND)?;
    let (mesh, assignments, path) = match snapshot {
        DisplaySnapshot::Layers { mesh, materials, path } => (mesh, materials, path),
        DisplaySnapshot::Geometry { mesh, path } => (mesh, Vec::new(), path),
        _ => return Err(bad(COMMAND, "a displayed 3D mesh is required")),
    };
    let picked = path.is_some();
    let path = path
        .or_else(|| strp(parameters, "path").filter(|path| !path.is_empty()).map(std::path::PathBuf::from))
        .ok_or_else(|| bad(COMMAND, "`path` is required"))?;
    DisplaySnapshot::valid_geometry(COMMAND, &mesh)?;

    let mut library = path.with_extension("mtl");
    let replace_materials = boolp(parameters, "replaceMaterials").unwrap_or(false);
    if path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| extension.eq_ignore_ascii_case("mtl")) {
        return Err(bad(COMMAND, "the OBJ destination cannot also be its MTL library"));
    }

    // The picker confirms only the OBJ, so give it a fresh companion on a name collision
    if picked && !replace_materials && library.symlink_metadata().is_ok() {
        const MAX_ALTERNATIVES: usize = 100;
        library = (1..=MAX_ALTERNATIVES)
            .map(|number| path.with_extension(format!("{number}.mtl")))
            .find(|candidate| candidate.symlink_metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound))
            .ok_or_else(|| bad(COMMAND, "no free companion library name. Choose a different OBJ file name"))?;
    }

    for destination in [&path, &library] {
        match destination.symlink_metadata() {
            Ok(metadata) if !metadata.is_file() => return Err(bad(COMMAND, format!("{} is not a regular file", destination.display()))),
            Ok(_) if destination == &library && !replace_materials => {
                return Err(bad(COMMAND, format!("the material library {} already exists. Choose a different OBJ file name", library.display())));
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(bad(COMMAND, format!("{}: {error}", destination.display()))),
            _ => {}
        }
    }

    let name = library.file_name().and_then(|name| name.to_str()).ok_or_else(|| bad(COMMAND, "the path needs a file name"))?;
    let (obj, mtl) = materialcraft_formats::mesh::obj_with_assignments(&mesh, name, &assignments)?;
    let geometry = materialcraft_formats::StagedFile::write(&path, obj.as_bytes())?;
    let materials = materialcraft_formats::StagedFile::write(&library, mtl.as_bytes())?;

    drop(obj);
    drop(mtl);
    publish_layers(geometry, materials, &library, replace_materials)?;

    // Count source parts even when an overlap splits one into several OBJ groups
    let parts = mesh.submeshes.len().max(1);
    Ok(json!({"path": path.display().to_string(), "materials": library.display().to_string(), "parts": parts, "triangles": mesh.triangle_count()}))
}

#[cfg(not(target_arch = "wasm32"))]
fn publish_layers(
    geometry: materialcraft_formats::StagedFile,
    materials: materialcraft_formats::StagedFile,
    library: &std::path::Path,
    replace_materials: bool,
) -> Result<()> {
    const COMMAND: &str = "view.3d.exportLayers";

    // Preserve the previous library on disk until the OBJ rename succeeds
    let previous = if replace_materials && library.try_exists().map_err(|error| bad(COMMAND, error.to_string()))? {
        Some(materialcraft_formats::StagedFile::backup(library)?)
    } else {
        None
    };

    materials.publish(previous.is_some())?;
    if let Err(error) = geometry.publish(true) {
        let rollback = match previous {
            Some(backup) => backup.publish(true),
            None => std::fs::remove_file(library).map_err(|error| materialcraft_formats::FormatError::Io(error.to_string())),
        };
        if let Err(failure) = rollback {
            return Err(bad(COMMAND, format!("OBJ publication failed: {error}. Could not roll back {}: {failure}", library.display())));
        }

        return Err(error.into());
    }

    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn failed_geometry_publication_preserves_the_previous_library_or_removes_the_new_one() {
    use materialcraft_formats::StagedFile;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("scene.obj");
    let library = path.with_extension("mtl");
    let attempt = |replace| {
        let geometry = StagedFile::write(&path, b"new geometry").unwrap();
        let materials = StagedFile::write(&library, b"new library").unwrap();

        // A directory created after preflight forces the second publication to fail
        std::fs::create_dir(&path).unwrap();
        let result = publish_layers(geometry, materials, &library, replace);
        std::fs::remove_dir(&path).unwrap();
        result
    };

    assert!(attempt(false).is_err());
    let orphan = library.exists();
    std::fs::write(&library, b"old library").unwrap();
    assert!(attempt(true).is_err());

    assert_eq!(std::fs::read(&library).unwrap(), b"old library");
    assert!(!orphan, "a failed export left an unreferenced library");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[cfg(target_arch = "wasm32")]
fn export_layers(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("view.3d.exportLayers", "exporting geometry by path needs the desktop app"))
}

/// Store the displayed mesh as an OBJ resource, in one undo step; returns the resource name
fn create_resource(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.createResource";
    let snapshot = take(session, COMMAND)?;
    let DisplaySnapshot::Geometry { mesh, .. } = snapshot else { return Err(bad(COMMAND, "a displayed 3D mesh is required")) };
    DisplaySnapshot::valid_geometry(COMMAND, &mesh)?;

    let base = crate::commands::strp(parameters, "name").map(materialcraft_formats::safe_file_name).filter(|name| !name.is_empty());
    let base = base.unwrap_or_else(|| "Scene".into());
    crate::folder_path::name(&base)?;

    let bytes = materialcraft_formats::mesh::obj_resource(&mesh)?;

    session.edit("Create 3D resource", |session| {
        let name = crate::file_cmds::resource_name(&session.pkg, "Resources", &base);
        let file = format!("{name}.obj");
        session.pkg.resources.push(materialcraft_core::Resource::new(name.clone(), file, bytes));

        Ok(json!({"name": name, "triangles": mesh.triangle_count()}))
    })
}

#[cfg(target_arch = "wasm32")]
fn export_geometry(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("view.3d.exportGeometry", "exporting geometry by path needs the desktop app"))
}
