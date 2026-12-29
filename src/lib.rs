//! The GitHub kind of the git host standard (`fs-module-git`): [`GitHubReader`] answers `HostCiRead` (the CI runs of a commit by their
//! workflow file, the host's own head of a ref) as facts, behind two ports: [`HttpGet`] and [`Clock`]. It owns no HTTP client, no token and no
//! clock. It reads, never writes (no dispatch, no re-run, no push).
//!
//! Pattern: Strategy (a kind behind `HostCiRead`) over Ports. Deviation: none.

#![deny(missing_docs)]
#![warn(clippy::pedantic)]

mod encode;
mod map;
mod ports;
mod reader;

pub use ports::{Clock, HttpGet, Response, Unreachable};
pub use reader::GitHubReader;
