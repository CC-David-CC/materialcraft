pub(super) enum Destination {
    Clipboard,
    #[cfg(not(target_arch = "wasm32"))]
    File(String),
}
