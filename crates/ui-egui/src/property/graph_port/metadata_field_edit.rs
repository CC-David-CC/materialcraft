use craft_behavior::value::EditEvents;
use materialcraft_engine::core::MetadataKind;

pub(super) enum MetadataFieldEdit {
    Key(EditEvents<String>),
    Text(EditEvents<String>),
    Resource(EditEvents<(String, String)>),
    Type(EditEvents<MetadataKind>),
}
