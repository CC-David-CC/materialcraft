use super::Source;
use materialcraft_core::ValueType;

pub(super) struct Register {
    pub(super) kind: ValueType,
    pub(super) source: Source,
}
