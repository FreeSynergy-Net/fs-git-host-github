//! The GitHub kind of the git host standard (`fs-module-git`): [`GitHubReader`] answers `HostCiRead` (the CI runs of a commit by their
//! workflow file, the host's own head of a ref) as facts, behind two ports: `HttpGet` of `fs-core-connections` and [`Clock`]. It owns no HTTP
//! client, no token and no clock. It reads, never writes (no dispatch, no re-run, no push).
//!
//! Pattern: Strategy (a kind behind `HostCiRead`) over Ports. Deviation: none.

#![deny(missing_docs)]
#![warn(clippy::pedantic)]

mod collect;
mod download;
mod encode;
mod map;
mod ports;
mod reader;
mod release_types;
mod release_words;

pub use collect::{AssetDownload, AttestationCheck, Checked, Collected, Downloaded, collect};
pub use download::{AssetHosts, HttpAssetDownload};
pub use ports::Clock;
pub use reader::{
    AssetRef, Candidate, CollectError, GitHubReader, Listing, MAX_CRATE_BYTES, ORG, Refusal,
};
