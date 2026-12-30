//! The property of a library entry a filter rule compares.

use materialcraft_engine::{LibraryEntry, LibraryItem};
use serde::{Deserialize, Serialize};

/// The property of a library entry a filter rule compares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleField {
    /// The item's unqualified name, shared by every placement.
    #[default]
    BaseName,
    /// The entry's id.
    Url,
    /// The category path, `Top` or `Top/Sub`.
    Category,
    /// The entry's tags.
    Tag,
    /// Data a user attached to the entry.
    UserData,
    /// The description.
    Description,
    /// Who made the entry.
    Author,
    /// The name the library shows.
    Label,
    /// The kind of file the entry comes from.
    Extension,
    /// The top category.
    Group,
}

impl RuleField {
    /// Every field, in the order the rule menu lists them.
    pub const ALL: [RuleField; 10] = [
        RuleField::BaseName,
        RuleField::Url,
        RuleField::Category,
        RuleField::Tag,
        RuleField::UserData,
        RuleField::Description,
        RuleField::Author,
        RuleField::Label,
        RuleField::Extension,
        RuleField::Group,
    ];

    /// The menu label.
    pub fn label(self) -> &'static str {
        match self {
            RuleField::BaseName => "Base Name",
            RuleField::Url => "Url",
            RuleField::Category => "Category",
            RuleField::Tag => "Tag",
            RuleField::UserData => "User Data",
            RuleField::Description => "Description",
            RuleField::Author => "Author",
            RuleField::Label => "Label",
            RuleField::Extension => "Extension",
            RuleField::Group => "Group",
        }
    }

    /// The value of this field on `entry`.
    pub fn of(self, entry: &LibraryEntry) -> &str {
        match self {
            RuleField::BaseName => match &entry.item {
                LibraryItem::Node { def } => def,
                LibraryItem::Operation { operation } => operation,
                LibraryItem::Pattern { kind } => kind.native_id(),
                LibraryItem::Comment => "comment",
                LibraryItem::Frame => "frame",
                LibraryItem::Pin => "pin",
                LibraryItem::ImageResource { resource, .. } => resource,
                LibraryItem::Environment { file } => file,
                LibraryItem::Instance { graph: path, .. } | LibraryItem::FunctionInstance { graph: path, .. } | LibraryItem::Bitmap { resource: path } => {
                    path.rsplit('/').next().unwrap_or(path)
                }
            },
            RuleField::Url => &entry.id,
            RuleField::Category => &entry.category,
            RuleField::Description => &entry.description,
            RuleField::Label => &entry.label,
            RuleField::Extension => match &entry.item {
                LibraryItem::Instance { package: source, .. }
                | LibraryItem::FunctionInstance { package: source, .. }
                | LibraryItem::Bitmap { resource: source }
                | LibraryItem::ImageResource { file: source, .. }
                | LibraryItem::Environment { file: source } => std::path::Path::new(source).extension().and_then(|extension| extension.to_str()).unwrap_or(""),
                _ => "",
            },
            RuleField::Group => entry.category.split('/').next().unwrap_or(""),
            RuleField::Tag | RuleField::UserData | RuleField::Author => match &entry.item {
                LibraryItem::ImageResource { tags, author, user_data, .. } => match self {
                    RuleField::Tag => tags,
                    RuleField::Author => author,
                    _ => user_data,
                },
                _ => "",
            },
        }
    }
}
