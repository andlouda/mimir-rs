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

    /// The same for what a client of the control interface asked for: the
    /// core holds its input apart from the user's. A core that makes no
    /// difference takes it as any other request.
    fn send_for_client(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        self.send(request)
    }

    /// The same for input of such a client that the user has just said yes
    /// to. A core that makes no difference takes it as any of a client's.
    fn send_on_a_yes(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        self.send_for_client(request)
    }
}

impl CoreClient for mimir_core::Core {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        Box::pin(mimir_core::Core::send(self, request))
    }

    fn send_for_client(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        Box::pin(mimir_core::Core::send_for_client(self, request))
    }

    fn send_on_a_yes(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        Box::pin(mimir_core::Core::send_on_a_yes(self, request))
    }
}
