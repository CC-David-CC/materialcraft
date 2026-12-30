use materialcraft_core::{Value, ValueType};
use materialcraft_nodes::{atomic::MaterialPlane, function::value_type};
use std::{
    fmt,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

type HostFallback = Box<dyn FnOnce() -> Option<Value> + Send>;

/// A typed function result that is only transferred for a host consumer.
pub struct DeviceValue {
    pub(crate) kind: ValueType,
    pub(crate) magnitude: f32,
    pub(crate) plane: Arc<dyn MaterialPlane>,
    host: OnceLock<Option<Value>>,
    pending: AtomicBool,
    readback_unreported: AtomicBool,
    fallback: Mutex<Option<HostFallback>>,
}

impl DeviceValue {
    pub(crate) fn new(kind: ValueType, magnitude: f32, plane: Arc<dyn MaterialPlane>, fallback: Option<HostFallback>) -> Self {
        Self {
            kind,
            magnitude,
            plane,
            host: OnceLock::new(),
            pending: AtomicBool::new(false),
            readback_unreported: AtomicBool::new(false),
            fallback: Mutex::new(fallback),
        }
    }

    pub(crate) fn host(&self) -> Option<&Value> {
        self.host
            .get_or_init(|| {
                let count = match self.kind {
                    ValueType::Float => 1,
                    ValueType::Float2 => 2,
                    ValueType::Float3 => 3,
                    ValueType::Float4 => 4,
                    _ => return None,
                };
                let fallback = self.fallback.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                if let Some(value) = self.plane.read_value() {
                    self.readback_unreported.store(true, Ordering::Release);
                    value_type::float_value(&value[..count]).ok().or_else(|| fallback.and_then(|retry| retry()))
                } else {
                    fallback.and_then(|retry| retry())
                }
            })
            .as_ref()
    }

    pub(crate) fn take_readback_bytes(&self) -> u64 {
        if self.readback_unreported.swap(false, Ordering::AcqRel) { self.plane.bytes() } else { 0 }
    }

    pub fn ready_host(&self) -> Option<&Value> {
        self.host.get().and_then(Option::as_ref)
    }

    /// The graph view requests the displayed value without waiting on the UI thread.
    pub fn request_host(self: &Arc<Self>, wake: impl FnOnce() + Send + 'static) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.host.get().is_none() && !self.pending.swap(true, Ordering::AcqRel) {
            let value = Arc::clone(self);
            if std::thread::Builder::new()
                .name("material-value-view".into())
                .spawn(move || {
                    value.host();
                    wake();
                })
                .is_err()
            {
                self.pending.store(false, Ordering::Release);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (&self.pending, Ordering::Relaxed);
            drop(wake);
        }
    }
}

impl fmt::Debug for DeviceValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceValue").field("kind", &self.kind).finish_non_exhaustive()
    }
}
