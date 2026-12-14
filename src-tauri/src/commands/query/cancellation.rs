// Query-local cancellation registry. Re-exported from query.rs for existing IPC and command consumers.
pub(super) struct AbortEntry {
    pub(super) owner: String,
    pub(super) generation: uuid::Uuid,
    pub(super) sender: Option<tokio::sync::oneshot::Sender<()>>,
}

pub(super) fn abort_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, AbortEntry>> {
    static REGISTRY: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, AbortEntry>>> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// A pooled session is reusable only after its entire request succeeds.
/// Cancellation can drop the future before an explicit error branch runs.
pub(crate) struct QueryLease<DB: sqlx::Database> {
    connection: sqlx::pool::PoolConnection<DB>,
    complete: bool,
}

impl<DB: sqlx::Database> QueryLease<DB> {
    pub(crate) fn new(connection: sqlx::pool::PoolConnection<DB>) -> Self {
        Self { connection, complete: false }
    }

    pub(crate) fn mark_complete(&mut self) { self.complete = true; }
}

impl<DB: sqlx::Database> std::ops::Deref for QueryLease<DB> {
    type Target = DB::Connection;
    fn deref(&self) -> &Self::Target { &self.connection }
}

impl<DB: sqlx::Database> std::ops::DerefMut for QueryLease<DB> {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.connection }
}

impl<DB: sqlx::Database> Drop for QueryLease<DB> {
    fn drop(&mut self) { if !self.complete { self.connection.close_on_drop(); } }
}

pub(crate) struct AbortGuard { token: String, generation: uuid::Uuid }

impl Drop for AbortGuard {
    fn drop(&mut self) {
        let mut registry = abort_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if registry.get(&self.token).is_some_and(|entry| entry.generation == self.generation) {
            registry.remove(&self.token);
        }
    }
}

pub(crate) fn validate_cancel_token(token: Option<&str>) -> Result<(), String> {
    if let Some(token) = token {
        if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("无效的取消令牌".into());
        }
    }
    Ok(())
}

pub(crate) fn abort_register_for(token: &str, owner: &str)
    -> Result<(AbortGuard, tokio::sync::oneshot::Receiver<()>), String>
{
    validate_cancel_token(Some(token))?;
    let mut registry = abort_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if registry.contains_key(token) { return Err("取消令牌正在使用，已拒绝重复请求".into()); }
    let generation = uuid::Uuid::new_v4();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    registry.insert(token.into(), AbortEntry { owner: owner.into(), generation, sender: Some(sender) });
    Ok((AbortGuard { token: token.into(), generation }, receiver))
}

/// Signal only the matching request. Keep the entry reserved until its owner exits.
/// Never reconnect by mutable config and terminate a process ID on another server.
pub fn cancel_abort_for(token: &str, owner: &str) -> bool {
    let mut registry = abort_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    registry.get_mut(token).filter(|entry| entry.owner == owner)
        .and_then(|entry| entry.sender.take()).is_some_and(|sender| sender.send(()).is_ok())
}
