use std::fmt;
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::transaction_tracker::TransactionTracker;
use crate::vfs::NFSFileSystem;

tokio::task_local! {
    static CLIENT_ADDR: String;
}

/// Client address ("ip:port") of the RPC request currently executing on this
/// task. Empty when called outside a request context.
pub fn current_client_addr() -> String {
    CLIENT_ADDR.try_with(|s| s.clone()).unwrap_or_default()
}

/// Run `fut` with the client address bound to the current task.
pub async fn scope_client<F: std::future::Future>(addr: String, fut: F) -> F::Output {
    CLIENT_ADDR.scope(addr, fut).await
}

#[derive(Clone)]
pub struct RPCContext {
    pub local_port: u16,
    pub client_addr: String,
    pub auth: crate::rpc::auth_unix,
    pub vfs: Arc<dyn NFSFileSystem + Send + Sync>,
    pub mount_signal: Option<mpsc::Sender<bool>>,
    pub export_name: Arc<String>,
    pub transaction_tracker: Arc<TransactionTracker>,
}

impl fmt::Debug for RPCContext {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("RPCContext")
            .field("local_port", &self.local_port)
            .field("client_addr", &self.client_addr)
            .field("auth", &self.auth)
            .finish()
    }
}
