//! `session.inspect`: everything an agent needs to verify its work without a screenshot

use craft_texture::Image;
use serde_json::{Value as J, json};

use crate::Session;

/// Count shared planes only once, without asking for host pixels.
pub(crate) fn preview_device_images(session: &Session) -> (usize, u64) {
    let mut planes = std::collections::HashSet::new();
    let mut bytes = 0u64;
    for graph in std::iter::once(&session.cooked).chain(session.material_cooked.values()) {
        for output in graph.nodes.values().flat_map(|node| node.outputs.iter()) {
            if let materialcraft_eval::NodeOutput::Device(image) = output
                && image.plane.bytes() != 0
                && planes.insert(std::sync::Arc::as_ptr(&image.plane).cast::<()>())
            {
                bytes = bytes.saturating_add(image.plane.bytes());
            }
        }
    }
    (planes.len(), bytes)
}

pub fn session(session: &Session, requested_graph: Option<usize>) -> J {
    let mut means = session.inspection_means.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = std::mem::take(&mut *means);
    let graph_index = requested_graph.unwrap_or(session.graph);
    let rendered = session.rendered_view3d();
    let material_models = std::iter::once((rendered.shader, &rendered.disabled, rendered.scattering_enabled(None)))
        .chain(rendered.materials.iter().map(|slot| (slot.shader, &slot.disabled, rendered.scattering_enabled(Some(slot)))))
        .collect::<Vec<_>>();
    let graph = session.pkg.graphs.get(graph_index);
    let cooked = (graph_index == session.graph).then_some(&session.cooked);
    if let Some(cooked) = cooked {
        cooked.prepare_preview_means();
        means.prepare(cooked);
    }

    let mut mean = |image: &Image| means.mean(&previous, image);
    let graph_json = graph.map(|graph| {
        let mut result = json!({
            "index": graph_index,
            "name": graph.name,
            "path": graph.sbs_path(),
            "kind": graph.kind(),
            "function": graph.function,
            "functionWarnings": crate::function_inspection::warnings(graph).into_iter().map(|(target, messages)| json!({"target": target, "messages": messages})).collect::<Vec<_>>(),
            "size": graph.size_px(),
            "format": graph.format,
            "seed": graph.seed,
            "seedMode": graph.seed_mode,
            "attributes": graph.attributes,
            "materialModel": graph.material_model,
            "icon": graph.icon,
            "template": graph.template,
            "exposed": graph.exposed,
            "presets": graph.presets,
            "inputs": graph.inputs,
            "inputImages": graph.input_images,
            "inputImagesLinear": graph.input_images_linear,
            "inputImagesFromFile": graph.input_images_from_file,
            "nodes": graph.nodes.iter().map(|node| {
                let entry = cooked.and_then(|cooked| cooked.nodes.get(&node.id));
                let (inputs, outputs) = materialcraft_eval::ports(&session.pkg, graph, node);
                let node_cooked = entry.map(|entry| json!({
                        "error": entry.error, "ms": entry.ms, "cached": entry.cached, "backend": entry.backend(), "gpu": entry.gpu.as_deref(),
                        "base": entry.base, "baseValues": entry.base_values, "parameters": entry.parameters,
                        "value": entry.outputs.first().and_then(materialcraft_eval::NodeOutput::as_value),
                        "size": entry.outputs.first().and_then(materialcraft_eval::NodeOutput::image_info).map(|(size,_)|size),
                        "kind": entry.outputs.first().and_then(materialcraft_eval::NodeOutput::image_info).map(|(_,kind)| if kind==craft_texture::Kind::Gray { "gray" } else { "color" }),
                        "thumbnailOnly": entry.outputs.first().is_some_and(materialcraft_eval::NodeOutput::is_thumbnail),
                        "mean": entry.outputs.first().and_then(|output| output.preview_mean().or_else(|| output.as_image().map(&mut mean))),
                    }));
                json!({
                    "id": node.id.0,
                    "def": node.def,
                    "instance": node.instance,
                    "label": if node.label.is_empty() { materialcraft_nodes::find(&node.def).map_or(node.def.as_str(), |definition| definition.label).to_string() } else { node.label.clone() },
                    "pos": node.pos,
                    "params": node.params,
                    "bindings": node.bindings,
                    "functions": node.functions,
                    "inputValues": node.input_values,
                    "imageInputs": node.image_inputs,
                    "base": node.base,
                    "disabled": node.disabled,
                    "inputs": inputs.iter().map(|port| &port.id).collect::<Vec<_>>(),
                    "outputs": outputs.iter().map(|port| &port.id).collect::<Vec<_>>(),
                    "cooked": node_cooked,
                })
            }).collect::<Vec<_>>(),
            "connections": graph.connections,
            "frames": graph.frames,
            "comments": graph.comments,
            "pins": graph.pins,
        });
        result["physicalSize"] = json!(graph.physical_size);
        if let Some(function) = &graph.output_size_function {
            result["outputSizeFunction"] = json!(function);
            match materialcraft_eval::graph_output_size(graph, session.environment) {
                Ok(size) => result["size"] = json!(size),
                Err(error) => result["sizeError"] = json!(error),
            }
        }

        if graph.absolute_output_size.is_some() || graph.relative_output_size.is_some() || graph.output_size_function.is_some() {
            let (mode, value) = graph.output_size_setting();
            result["outputSizeMode"] = json!(mode);
            result["outputSizeValue"] = json!(value);
        }

        if let Some(function) = &graph.seed_function {
            result["seedFunction"] = json!(function);
        }
        result["pixelSize"] = json!(graph.pixel_size);
        result["pixelSizeMode"] = json!(graph.pixel_size_mode);
        result["pixelRatio"] = json!(graph.pixel_ratio);
        result["pixelRatioMode"] = json!(graph.pixel_ratio_mode);
        result["tiling"] = json!(graph.tiling);
        result["tilingMode"] = json!(graph.tiling_mode);
        result
    });

    let (planes, bytes) = preview_device_images(session);
    json!({
        "previewWork": {
            "gpuOperations": session.cooked.gpu_work.operations,
            "hostImageOperations": session.cooked.gpu_work.host_images,
            "dispatches": session.cooked.gpu_work.dispatches,
            "inputUploadBytes": session.cooked.gpu_work.input_upload_bytes,
            "readbackBytes": session.cooked.gpu_work.readback_bytes,
        },
        "previewDeviceImages": {"planes": planes, "bytes": bytes,
            "cacheBudgetBytes": session.cooked.preview_cache.budget(),
            "cacheAdmissionBytes": session.cooked.preview_cache.admission(),
            "cacheMissingSamples": session.cooked.preview_cache.missing_samples(),
            "cacheBytes": session.cooked.preview_cache.bytes(),
            "cachePlanes": session.cooked.preview_cache.len()},
        "documents": session.inspect_documents(),
        "graphTabs": session.inspect_graph_tabs(),
        "package": crate::package_property_commands::inspect(session, session.document_id).ok(),
        "graphs": session.pkg.graphs.iter().enumerate().map(|(index, graph)| json!({"index": index, "name": graph.name, "path": graph.sbs_path(), "nodes": graph.nodes.len(), "kind": graph.kind()})).collect::<Vec<_>>(),
        "openGraph": graph.map(|_| session.graph),
        "graph": graph_json,
        "annotationSelection": session.annotation_selection,
        "annotationTarget": session.annotation_target,
        "selection": session.selection.iter().map(|index| index.0).collect::<Vec<_>>(),
        "view2d": session.view2d,
        "view3d": session.view3d,
        "effectiveShader": rendered.shader.id(),
        "material3d": {
            "assignments": session.material_preview,
            "graphValues": session.material_graph_values(),
            "storedOnly": materialcraft_geom::view::PARAMETERS.iter().filter(|parameter| !parameter.rendered).map(|parameter| parameter.id).collect::<Vec<_>>(),
            "channels": session.material_preview.sources(&session.pkg).into_iter().map(|(channel, source)| {
                let image = session.channel_output(channel, &source).and_then(materialcraft_eval::NodeOutput::as_image);
                let usage = source.usage(&session.pkg, channel);
                let automatic = !session.material_preview.channels.contains_key(&channel);
                let parameter = materialcraft_geom::view::PARAMETERS.iter().find(|parameter| parameter.usage == Some(channel.switch().id()));
                let enabled = material_models.iter().enumerate().filter_map(|(index, &(shader, disabled, scatter))| {
                    let parameter = parameter?;
                    let scattering = parameter.group == "Subsurface";
                    (parameter.applies_to(shader) && !disabled.contains(parameter.id) && (!scattering || scatter)).then_some(index)
                }).collect::<Vec<_>>();
                json!({"channel": channel, "source": source, "automatic": automatic, "usage": usage,
                    "parameter": parameter.map(|p| p.id), "enabledSlots": enabled, "scalar": channel.is_scalar(),
                    "size": image.map(|image| [image.width(), image.height()]), "mean": image.map(&mut mean),
                    "error": session.channel_error(channel, &source)})
            }).collect::<Vec<_>>(),
        },
        "camera": session.camera,
        "environment": session.environment,
        "cookMs": session.cooked.ms,
        "dirty": session.dirty,
        "history": session.history(),
        "historyPreferences": session.history_prefs,
        "libraryCachePreferences": session.library_cache_prefs,
        "cookResources": session.cook_resources,
        "canUndo": session.can_undo(),
        "canRedo": session.can_redo(),
        "log": session.log.iter().rev().take(20).collect::<Vec<_>>(),
    })
}
