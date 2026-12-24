//! Shared HTTP plumbing: timeouts, retries for reads, error mapping.

use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::model::CourierKind;

/// Retries for **read** calls (track, cities, rates, labels, COD reports).
/// Bookings and cancellations are never retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Extra attempts after the first.
    pub retries: u32,
    /// First backoff; doubles each time.
    pub base_delay: Duration,
    /// Backoff cap.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            retries: 2,
            base_delay: Duration::from_millis(300),
            max_delay: Duration::from_secs(5),
        }
    }
}

impl RetryPolicy {
    /// No retries.
    #[must_use]
    pub const fn none() -> Self {
        RetryPolicy {
            retries: 0,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    fn delay(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
        self.base_delay.saturating_mul(factor).min(self.max_delay)
    }
}

/// Whether a request is safe to repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Idempotent {
    Yes,
    No,
}

#[derive(Debug, Clone)]
pub(crate) struct Http {
    pub(crate) client: reqwest::Client,
    pub(crate) courier: CourierKind,
    pub(crate) retry: RetryPolicy,
}

/// A raw response.
pub(crate) struct Reply {
    pub(crate) status: u16,
    #[allow(dead_code)] // unused when only `leopards` is enabled (no PDF endpoint)
    pub(crate) content_type: String,
    pub(crate) body: Vec<u8>,
}

impl Reply {
    pub(crate) fn json(&self, courier: CourierKind) -> Result<Value> {
        serde_json::from_slice(&self.body).map_err(|e| {
            Error::Decode(format!(
                "{courier} sent non-JSON ({e}): {}",
                truncate(&String::from_utf8_lossy(&self.body))
            ))
        })
    }

    #[allow(dead_code)]
    pub(crate) fn is_pdf(&self) -> bool {
        self.content_type.contains("pdf") || self.body.starts_with(b"%PDF")
    }
}

pub(crate) fn truncate(s: &str) -> String {
    if s.len() <= 2048 {
        return s.to_owned();
    }
    let mut end = 2048;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

impl Http {
    pub(crate) fn new(courier: CourierKind, timeout: Duration, retry: RetryPolicy) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(concat!("pk-courier/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Config(format!("HTTP client: {e}")))?;
        Ok(Http {
            client,
            courier,
            retry,
        })
    }

    pub(crate) fn request(&self, method: Method, url: &str) -> RequestBuilder {
        self.client.request(method, url)
    }

    /// Send, retrying reads on network errors, 429 and 5xx. 4xx other than 401/403/404/429
    /// come back as a `Reply` so the caller can read the courier's error body.
    pub(crate) async fn send(
        &self,
        build: impl Fn() -> RequestBuilder,
        idem: Idempotent,
    ) -> Result<Reply> {
        let attempts = if idem == Idempotent::Yes {
            self.retry.retries + 1
        } else {
            1
        };
        let mut last = None;
        for attempt in 0..attempts {
            if attempt > 0 {
                tokio::time::sleep(self.retry.delay(attempt - 1)).await;
            }
            match self.once(build()).await {
                Ok(r) => return Ok(r),
                Err(e) if e.is_retryable() => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| Error::Network("no attempt made".into())))
    }

    async fn once(&self, rb: RequestBuilder) -> Result<Reply> {
        let resp: Response = rb.send().await.map_err(|e| Error::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let body = resp
            .bytes()
            .await
            .map_err(|e| Error::Network(e.to_string()))?
            .to_vec();
        let text = || truncate(&String::from_utf8_lossy(&body));
        match status {
            401 | 403 => Err(Error::Auth {
                courier: self.courier,
                message: text(),
            }),
            404 => Err(Error::NotFound {
                courier: self.courier,
                message: text(),
            }),
            429 | 500..=599 => Err(Error::Status {
                courier: self.courier,
                status,
                body: text(),
            }),
            _ => Ok(Reply {
                status,
                content_type,
                body,
            }),
        }
    }
}

/// Turn a non-2xx reply into an error, using the courier's message if present.
pub(crate) fn ensure_success(courier: CourierKind, reply: &Reply) -> Result<()> {
    if (200..300).contains(&reply.status) {
        return Ok(());
    }
    let body = String::from_utf8_lossy(&reply.body);
    let message = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| crate::json::find_str(&v, &["message", "error", "statusMessage", "msg"]))
        .unwrap_or_else(|| truncate(&body));
    if reply.status == 400 || reply.status == 422 {
        return Err(Error::Rejected {
            courier,
            code: Some(reply.status.to_string()),
            message,
        });
    }
    Err(Error::Status {
        courier,
        status: reply.status,
        body: message,
    })
}

/// Join a base URL and a path with exactly one slash.
pub(crate) fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps() {
        let p = RetryPolicy::default();
        assert_eq!(p.delay(0), Duration::from_millis(300));
        assert_eq!(p.delay(1), Duration::from_millis(600));
        assert_eq!(p.delay(10), Duration::from_secs(5));
        assert_eq!(p.delay(40), Duration::from_secs(5));
    }

    #[test]
    fn joins() {
        assert_eq!(join("https://a.b/", "/api/x"), "https://a.b/api/x");
        assert_eq!(join("https://a.b", "api/x"), "https://a.b/api/x");
    }
}
