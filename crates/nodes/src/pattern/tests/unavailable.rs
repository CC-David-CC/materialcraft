pub(super) struct Unavailable;

impl crate::atomic::BlurExecutor for Unavailable {
    fn execute(
        &self,
        _: &craft_texture::Image,
        _: &[crate::atomic::BlurAxis],
        _: materialcraft_core::OutputFormat,
        _: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<(craft_texture::Image, crate::atomic::BlurExecution)> {
        None
    }

    fn require_fx_map_gpu(&self) -> bool {
        true
    }
}
