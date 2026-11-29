//! Private loopback endpoint supplied by the host, never by a pasted code.
use super::*;
use serde::Deserialize;

#[derive(Clone, Deserialize)]
pub(super) struct BrowserConnection {
  pub port: u16,
  pub key: String,
  /// The host makes the calls: its sandbox keeps this process off the loopback.
  #[serde(default)]
  pub relay: bool,
}
impl BrowserConnection {
  pub fn validate(&self) -> Result<(), String> {
    if self.port <= 1024
      || !(32..=128).contains(&self.key.len())
      || !self.key.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
      return Err("Invalid desktop browser connection".into());
    }
    Ok(())
  }
}

impl AccessController {
  pub(super) async fn request(
    &self,
    connection: &BrowserConnection,
    path: &str,
    body: Value,
  ) -> Result<Value, String> {
    let seconds = if path == "resolve" { 19 } else { 10 };
    let (status, value) = if connection.relay {
      self.relayed(path, body, seconds).await?
    } else {
      self.direct(connection, path, body, seconds).await?
    };
    if !(200..300).contains(&status) {
      if value["code"] == "session_expired" {
        return Err("The Firefox session expired. Sign in again in the Qobuz settings.".into());
      }
      return Err(
        match status {
          401 | 403 => "Reconnect Firefox from the Qobuz settings.",
          409 => "Finish signing in with Firefox. The account check completes automatically.",
          429 => "The browser is preparing other tracks. Try again shortly.",
          _ => "Firefox could not complete the request. Check the Qobuz settings.",
        }
        .into(),
      );
    }
    Ok(value)
  }

  async fn direct(
    &self,
    connection: &BrowserConnection,
    path: &str,
    body: Value,
    seconds: u64,
  ) -> Result<(u16, Value), String> {
    let mut response = self
      .network
      .post(format!("http://127.0.0.1:{}/{}", connection.port, path))
      .timeout(Duration::from_secs(seconds))
      .bearer_auth(&connection.key)
      .json(&body)
      .send()
      .await
      .map_err(|_| "Restart Qobuz from the plugin manager and try again.")?;
    let status = response.status().as_u16();
    if response.content_length().is_some_and(|n| n > 2 * 1024 * 1024) {
      return Err("Browser reply exceeded its limit".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Browser reply interrupted")? {
      if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
        return Err("Browser reply exceeded its limit".into());
      }
      bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid browser reply")?;
    Ok((status, value))
  }

  /// The same call, made by the host with the key it holds; it answers with
  /// the browser's status and JSON reply, already bounded.
  async fn relayed(&self, path: &str, body: Value, seconds: u64) -> Result<(u16, Value), String> {
    let answer = self
      .host
      .call(
        "desktop.request",
        serde_json::json!({"path": path, "body": body, "timeout": seconds}),
        Duration::from_secs(seconds + 5),
      )
      .await
      .map_err(|_| "Restart Qobuz from the plugin manager and try again.")?;
    let status = answer["status"].as_u64().and_then(|status| u16::try_from(status).ok()).ok_or("Invalid browser reply")?;
    Ok((status, answer["body"].clone()))
  }
}
