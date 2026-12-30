use craft_ui::runtime::commands::CommandRef;

/// A quick-strip button and the optional node type that supplies its colours.
pub(super) struct QuickNodeTile {
    pub(super) icon: &'static str,
    pub(super) command: CommandRef,
    pub(super) label: Option<&'static str>,
    pub(super) node: Option<super::NodeType<'static>>,
}
