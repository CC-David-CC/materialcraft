use std::sync::{Arc, mpsc::Receiver};

/// A plain scene or an environment's lighting building on a worker thread, with the key of what it builds
pub(super) struct BuildJob<T> {
    pub(super) key: String,
    pub(super) rx: Receiver<Arc<T>>,
}
