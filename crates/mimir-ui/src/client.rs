//! The core as the interface sees it.

use std::future::Future;
use std::pin::Pin;

use mimir_proto::{Request, Response};

/// Takes requests for the core. The interface only ever talks to the core
/// through this and through the events it is handed, so that the core can
/// move into a process of its own without the interface changing.
pub trait CoreClient: 'static {
    /// Queues a request now and returns the future of its response.
    /// Requests reach the core in the order of the calls, whether or not
    /// anyone awaits the responses.
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>>;
}

impl CoreClient for mimir_core::Core {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        Box::pin(mimir_core::Core::send(self, request))
    }
}
