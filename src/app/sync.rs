//! The sync worker: runs the queued remote operations in order.
use super::*;

/// The sync worker: runs the queued ops through the backend strictly in order. After
/// the first error it sends nothing more (each later op is answered with `NOT_SENT`)
/// until the app has reloaded and cleared `stopped`: later ops build on the failed one.
/// Each op runs in its own task, so a panic in a backend is an error of that op and
/// doesn't end the worker (which would leave `pending` above zero for good).
pub async fn sync_worker(
    backend: Arc<dyn Backend>,
    mut op_rx: tokio::sync::mpsc::UnboundedReceiver<RemoteOp>,
    tx: tokio::sync::mpsc::UnboundedSender<Msg>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    // placeholder id → real id, for issues created in this session
    let mut ids = HashMap::new();
    while let Some(op) = op_rx.recv().await {
        if stopped.load(Ordering::SeqCst) {
            let _ = tx.send(Msg::OpDone(Err(crate::backend::NOT_SENT.to_string())));
            continue;
        }
        let op = op.translate(&ids);
        let r = if let RemoteOp::CreateIssue { temp_item, temp_content, .. } = &op {
            let (b, o) = (backend.clone(), op.clone());
            let r = isolated(tokio::spawn(async move { b.create_issue(&o).await })).await;
            if let Ok(c) = &r {
                ids.insert(temp_item.clone(), c.item_id.clone());
                ids.insert(temp_content.clone(), c.content_id.clone());
            }
            let _ = tx.send(Msg::Created(temp_item.clone(), r.clone()));
            r.map(|_| ())
        } else {
            let (b, o) = (backend.clone(), op.clone());
            isolated(tokio::spawn(async move { b.execute(&o).await })).await
        };
        if r.is_err() {
            stopped.store(true, Ordering::SeqCst);
        }
        let _ = tx.send(Msg::OpDone(r));
    }
}

/// The result of one backend call run as its own task; a panic becomes an error.
pub(super) async fn isolated<T>(task: tokio::task::JoinHandle<anyhow::Result<T>>) -> Result<T, String> {
    match task.await {
        Ok(r) => r.map_err(|e| format!("{e:#}")),
        Err(e) if e.is_panic() => {
            let p = e.into_panic();
            let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned());
            Err(format!("internal error in the backend: {}", why.unwrap_or_else(|| "panic".into())))
        }
        Err(e) => Err(format!("internal error in the backend: {e}")),
    }
}

/// Keys that move issues (and so rank them in the tracker).
pub(super) fn is_rank_key(k: KeyEvent) -> bool {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    match k.code {
        KeyCode::Char('J' | 'K' | ',') => !ctrl,
        KeyCode::Char('j' | 'k') => ctrl,
        KeyCode::Up | KeyCode::Down => ctrl || shift,
        KeyCode::Char(c) => ")!@#$%^&*(".contains(c),
        _ => false,
    }
}

/// Is this error a missing connection (network, DNS, timeout) rather than an answer
/// from the tracker? reqwest describes all of those as "error sending request".
pub fn is_offline_error(e: &str) -> bool {
    let e = e.to_lowercase();
    ["error sending request", "dns error", "connection refused", "network is unreachable", "timed out"].iter().any(|m| e.contains(m))
}

