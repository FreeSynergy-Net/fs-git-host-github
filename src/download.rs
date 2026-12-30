//! The download of one release asset over the HTTP port: the API names the place (a move, never followed by the connection), the kind
//! checks that place against its allow list and reads the bytes from a SECOND port pinned to that host (it never held a credential).
//! One hop only: a move from the second port is a refusal. The location the API names carries a short-lived signed query: it is NEVER in an
//! error, a log or a report here (reason codes only). The ceiling and the expected length are the size the host listed, so a short or
//! long body fails; the digest is computed here from the bytes.
//!
//! Pattern: Adapter (the `AssetDownload` port of `collect` over the connection port).

use async_trait::async_trait;
use fs_core_connections::{
    AcceptKind, ByteCeiling, GetOptions, HttpGet, Outcome, ServiceEndpoint, Stop,
};
use fs_format_cargo_index::{RepoFacts, sha256_hex};

use crate::collect::{AssetDownload, Downloaded};
use crate::reader::AssetRef;

/// The second ports, pinned to the hosts a move may name. A host that is not on the allow list gets no port.
pub trait AssetHosts: Send + Sync {
    /// The port pinned to the host of `location`, or `None` when that host is not allowed.
    fn pinned(&self, location: &ServiceEndpoint) -> Option<Box<dyn HttpGet + '_>>;
}

/// The assets of the organisation's releases over the API port `A` and the pinned ports of `H`.
pub struct HttpAssetDownload<A, H> {
    api: A,
    hosts: H,
}

impl<A: HttpGet, H: AssetHosts> HttpAssetDownload<A, H> {
    /// A downloader over the API port and the allow-listed hosts.
    #[must_use]
    pub fn new(api: A, hosts: H) -> Self {
        Self { api, hosts }
    }
}

#[async_trait]
impl<A: HttpGet, H: AssetHosts> AssetDownload for HttpAssetDownload<A, H> {
    async fn download(&self, repo: &RepoFacts, asset: &AssetRef) -> Result<Downloaded, String> {
        let ceiling = ByteCeiling::new(asset.size.max(1))
            .map_err(|_| "the listed size is over the ceiling".to_owned())?;
        let options = GetOptions::new(ceiling)
            .with_accept(AcceptKind::OctetStream)
            .with_expected_len(asset.size);
        let path = format!("/repos/{}/releases/assets/{}", repo.slug, asset.id);
        let mut nothing = |_: &[u8]| Ok(());
        let first = self
            .api
            .get_into(&path, options, None, &mut nothing)
            .await
            .map_err(|e| format!("the API did not answer: {}", e.reason().as_str()))?;
        let Outcome::Moved { location } = first.outcome() else {
            return Err("the API did not name a place for the bytes".into());
        };
        let second = self
            .hosts
            .pinned(location)
            .ok_or_else(|| "the place of the bytes is not an allowed host".to_owned())?;
        let mut bytes = Vec::with_capacity(usize::try_from(asset.size).unwrap_or(0));
        // the sink has its own bound: past the listed size it refuses, whatever the port does
        let listed = usize::try_from(asset.size).unwrap_or(usize::MAX);
        let mut keep = |chunk: &[u8]| {
            if bytes.len().saturating_add(chunk.len()) > listed {
                return Err(Stop::Refused);
            }
            bytes.extend_from_slice(chunk);
            Ok(())
        };
        let head = second
            .get_into(location.path(), options, None, &mut keep)
            .await
            .map_err(|e| format!("the bytes did not come: {}", e.reason().as_str()))?;
        if !matches!(head.outcome(), Outcome::Body) || head.status() != 200 {
            return Err("the host of the bytes did not answer with them".into());
        }
        if bytes.len() as u64 != asset.size {
            return Err("the bytes are not as long as the host listed".into());
        }
        Ok(Downloaded {
            sha256: sha256_hex(&bytes),
            bytes,
        })
    }
}
