/// How much work one FX-Map may take, as a multiple of the ordinary limits on visits, repeated shapes and drawn pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PatternBudget(u32);

impl Default for PatternBudget {
    fn default() -> Self {
        Self(1)
    }
}

impl PatternBudget {
    /// Leaves room for large exports while a pattern that never ends still stops.
    pub const MAX: u32 = 256;

    /// `None` outside 1 to [`Self::MAX`].
    pub fn new(multiple: u32) -> Option<Self> {
        (1..=Self::MAX).contains(&multiple).then_some(Self(multiple))
    }

    pub(super) fn visits(self, ordinary: usize) -> usize {
        ordinary.saturating_mul(self.0 as usize)
    }

    pub(super) fn raster(self, ordinary: u64) -> u64 {
        ordinary.saturating_mul(u64::from(self.0))
    }
}
