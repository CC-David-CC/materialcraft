use std::sync::mpsc::Receiver;

use super::{Destination, FramePixels};

pub(crate) struct RenderExport {
    pub(super) destination: Destination,
    pub(super) result: Receiver<Result<FramePixels, &'static str>>,
}
