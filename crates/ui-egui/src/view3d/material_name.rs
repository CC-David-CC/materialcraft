/// The name typed so far. A new dialog offers `Material`.
#[derive(Clone, PartialEq)]
pub(super) struct MaterialName(pub(super) String);

impl Default for MaterialName {
    fn default() -> Self {
        Self("Material".into())
    }
}
