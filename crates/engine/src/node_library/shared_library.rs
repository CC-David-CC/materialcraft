use super::NodeLibrary;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct SharedLibrary {
    current: Mutex<Option<Arc<NodeLibrary>>>,
    loading: Mutex<()>,
}

impl SharedLibrary {
    fn current(&self) -> Option<Arc<NodeLibrary>> {
        self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub(super) fn get(&self, reload: bool, load: impl FnOnce(Option<&NodeLibrary>) -> NodeLibrary) -> Arc<NodeLibrary> {
        if !reload && let Some(current) = self.current() {
            return current;
        }

        // Readers keep the preceding snapshot while a writer loads its replacement
        let _loading = self.loading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = self.current();
        if !reload && let Some(current) = previous {
            return current;
        }

        let library = Arc::new(load(previous.as_deref()));
        *self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(library.clone());
        library
    }
}
