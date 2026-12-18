//! Foreign-implemented event callback.

use std::sync::Arc;

use crate::{CoreError, CoreEvent};

/// Receives [`CoreEvent`] notifications from the core engine.
///
/// Implemented in Swift / Kotlin. Methods are invoked from the background file-watcher thread and
/// synchronously from mutating [`crate::CoreEngine`] methods; implementations must return quickly
/// and dispatch UI updates asynchronously. Never block synchronously on a thread that may call
/// [`crate::CoreEngine::close`] (e.g. macOS main thread `sync` or Android main looper wait), or
/// shutdown can deadlock while joining the watcher thread. Returning `Err` (or throwing) is
/// logged by the engine and never stops file watching.
#[uniffi::export(foreign)]
pub trait CoreEventListener: Send + Sync {
    /// Handles one core event.
    ///
    /// # Errors
    ///
    /// The engine only logs the error, so implementations may throw any [`CoreError`] they like.
    fn on_event(&self, event: CoreEvent) -> Result<(), CoreError>;
}

/// Adapts a foreign listener to the `foldclip-core` callback trait.
#[derive(Clone)]
pub(crate) struct ListenerBridge(Arc<dyn CoreEventListener>);

impl ListenerBridge {
    pub(crate) fn new(listener: Arc<dyn CoreEventListener>) -> Self {
        Self(listener)
    }
}

impl foldclip_core::CoreEventListener for ListenerBridge {
    fn on_event(&self, event: foldclip_core::CoreEvent) {
        if let Err(err) = self.0.on_event(CoreEvent::from(event)) {
            eprintln!("foldclip-ffi: core event listener failed: {err:?}");
        }
    }
}
