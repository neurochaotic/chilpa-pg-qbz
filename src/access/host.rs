//! Calls this plugin makes to Chilpa over its own JSON-line channel.
//!
//! Where the host says so (Windows, whose sandbox keeps a plugin off the
//! loopback), the desktop browser is reached through the host instead of
//! directly.
use serde_json::{json, Value};
use std::{
  collections::HashMap,
  sync::atomic::{AtomicU64, Ordering},
  time::Duration,
};
use tokio::sync::{mpsc, oneshot, Mutex};

type Waiting = oneshot::Sender<Result<Value, String>>;

#[derive(Default)]
pub struct Host {
  /// Weak, so the plugin's output still closes when its input ends.
  out: std::sync::Mutex<Option<mpsc::WeakSender<Value>>>,
  pending: Mutex<HashMap<String, Waiting>>,
  next: AtomicU64,
}

impl Host {
  /// The channel the plugin's replies already go out on.
  pub fn attach(&self, out: mpsc::Sender<Value>) {
    *self.out.lock().unwrap_or_else(|error| error.into_inner()) = Some(out.downgrade());
  }

  pub async fn call(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
    let out = self.out.lock().unwrap_or_else(|error| error.into_inner()).as_ref().and_then(mpsc::WeakSender::upgrade);
    let out = out.ok_or("Chilpa is not connected.")?;
    let id = format!("host-{}", self.next.fetch_add(1, Ordering::Relaxed));
    let (sender, receiver) = oneshot::channel();
    self.pending.lock().await.insert(id.clone(), sender);
    let request = json!({"jsonrpc":"2.0","method":"host.request","params":{"id":id,"method":method,"params":params}});
    if out.send(request).await.is_err() {
      self.pending.lock().await.remove(&id);
      return Err("Chilpa disconnected.".into());
    }
    let answer = tokio::time::timeout(wait, receiver).await;
    self.pending.lock().await.remove(&id);
    answer
      .map_err(|_| "Chilpa did not answer in time.".to_string())?
      .map_err(|_| "Chilpa disconnected.".to_string())?
  }

  /// A `host.reply` from Chilpa, matched to the call that waits for it.
  pub async fn reply(&self, params: &Value) {
    let waiting = self.pending.lock().await.remove(params["id"].as_str().unwrap_or_default());
    if let Some(waiting) = waiting {
      let _ = waiting.send(match params["error"].as_str() {
        Some(error) => Err(error.into()),
        None => Ok(params["result"].clone()),
      });
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn a_call_waits_for_its_own_reply() {
    let host = std::sync::Arc::new(Host::default());
    let (out, mut sent) = mpsc::channel(4);
    host.attach(out.clone());
    let caller = host.clone();
    let call = tokio::spawn(async move {
      caller.call("desktop.request", json!({"path":"setup"}), Duration::from_secs(5)).await
    });
    let request = sent.recv().await.unwrap();
    assert_eq!(request["method"], "host.request");
    assert_eq!(request["params"]["method"], "desktop.request");
    let id = request["params"]["id"].clone();
    host.reply(&json!({"id":"host-other","result":{"status":500}})).await;
    host.reply(&json!({"id":id,"result":{"status":200,"body":{}}})).await;
    assert_eq!(call.await.unwrap().unwrap(), json!({"status":200,"body":{}}));
  }

  #[tokio::test]
  async fn an_error_from_chilpa_is_the_call_error() {
    let host = std::sync::Arc::new(Host::default());
    let (out, mut sent) = mpsc::channel(4);
    host.attach(out.clone());
    let caller = host.clone();
    let call = tokio::spawn(async move { caller.call("desktop.request", json!({}), Duration::from_secs(5)).await });
    let id = sent.recv().await.unwrap()["params"]["id"].clone();
    host.reply(&json!({"id":id,"error":"The desktop companion is not running."})).await;
    assert_eq!(call.await.unwrap().unwrap_err(), "The desktop companion is not running.");
  }

  #[tokio::test]
  async fn the_host_link_does_not_keep_the_output_open() {
    let host = Host::default();
    let (out, mut sent) = mpsc::channel::<Value>(4);
    host.attach(out.clone());
    drop(out);
    assert!(sent.recv().await.is_none());
    assert!(host.call("desktop.request", json!({}), Duration::from_secs(5)).await.is_err());
  }

  #[tokio::test]
  async fn without_chilpa_a_call_fails_at_once() {
    assert!(Host::default().call("desktop.request", json!({}), Duration::from_secs(5)).await.is_err());
  }
}
