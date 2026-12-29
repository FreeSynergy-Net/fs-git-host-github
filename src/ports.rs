//! The two ports of the kind: the HTTP read and the clock. The kind owns no HTTP client and no token: the one HTTP implementation of the
//! system (https only, allow-listed host `api.github.com`, bounded, the lease taken per call from the vault door) is composed in, and the
//! clock is the composition's.
//!
//! Pattern: Ports (hexagonal): both traits are implemented by the composition, rows use fakes.

use async_trait::async_trait;
use fs_kernel_types::Utc;

/// What one GET answered. The body is bounded by the implementation (at most 1 MiB) and never holds the token.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// The `ETag` header, when present.
    pub etag: Option<String>,
    /// `x-ratelimit-remaining`, when present.
    pub remaining: Option<u32>,
    /// `x-ratelimit-reset` (seconds since the epoch), when present.
    pub reset: Option<i64>,
    /// `retry-after` (seconds), when present.
    pub retry_after: Option<u64>,
    /// The body.
    pub body: Vec<u8>,
}

/// The host could not be reached (a network error, a timeout, an answer over the bound).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreachable;

/// One GET against the host's API.
#[async_trait]
pub trait HttpGet: Send + Sync {
    /// `path` is the part after the host (`/repos/<owner>/<name>/actions/runs?...`), built by this kind from checked values only.
    /// `if_none_match` is an `ETag` this kind already holds (a 304 costs no rate budget).
    ///
    /// # Errors
    /// [`Unreachable`] when there is no answer.
    async fn get(&self, path: &str, if_none_match: Option<&str>) -> Result<Response, Unreachable>;
}

/// The kind's clock.
pub trait Clock: Send + Sync {
    /// Now.
    fn now(&self) -> Utc;
}
