use super::{embedded::encode_embedded, sbs_writer::SbsWriter, xml::xml_escape};
use crate::Result;
use materialcraft_core::Resource;
use std::fmt::Write;

pub(super) fn write(content: &mut String, resource: &Resource, writer: &mut SbsWriter) -> Result<()> {
    let file = resource.file.to_ascii_lowercase();
    let kind = if file.ends_with(".svg") {
        "svg"
    } else if resource.is_mesh() {
        "scene"
    } else if super::resource_replacement::is_font(&file) {
        "font"
    } else {
        "bitmap"
    };
    let ext = resource.file.rsplit_once('.').map_or("png", |(_, e)| e);
    let source = if !resource.source.is_empty() && resource.bytes.is_empty() {
        format!("<externalcopy><filename v=\"{}\"/></externalcopy>", xml_escape(&resource.source))
    } else {
        format!("<binembedded><datalength v=\"{}\"/><strdata v=\"{}\"/></binembedded>", resource.bytes.len(), encode_embedded(resource.bytes.as_slice())?)
    };
    let _ = write!(
        content,
        "<resource><identifier v=\"{}\"/><uid v=\"{}\"/><type v=\"{}\"/><format v=\"{}\"/><filepath v=\"\"/>",
        xml_escape(&resource.name),
        writer.next_uid(),
        kind,
        xml_escape(ext)
    );
    if resource.attributes != (materialcraft_core::Attributes { hide_in_library: true, ..Default::default() }) {
        content.push_str("<attributes>");
        super::graph_attributes::write_fields(content, &resource.attributes);
        content.push_str("</attributes>");
    }
    let _ = write!(content, "<source>{source}</source></resource>");
    Ok(())
}
