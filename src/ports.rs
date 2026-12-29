//! The clock port of the kind. The HTTP read is the port `HttpGet` of `fs-core-connections` (the one HTTP implementation of the system:
//! https only, allow-listed host, bounded, the token from a lease per call); the clock is the composition's.
//!
//! Pattern: Port (hexagonal): implemented by the composition, rows use a fixed one.

use fs_kernel_types::Utc;

/// The kind's clock.
pub trait Clock: Send + Sync {
    /// Now.
    fn now(&self) -> Utc;
}
