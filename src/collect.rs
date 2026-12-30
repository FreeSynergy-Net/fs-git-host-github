//! From the listing to what the index writer takes in: download every candidate asset, attest it, and offer the result as the three
//! traits of the pure library (`Releases`, `CrateFiles`, `Attestations`). The two outside steps are PORTS of this crate ([`AssetDownload`]
//! and [`AttestationCheck`]): this crate starts no process and holds no signature code.
//!
//! Pattern: Adapter (the collected result behind the pure library's traits) over two ports.

use std::collections::BTreeMap;

use async_trait::async_trait;
use fs_format_cargo_index::{Asset, Attestations, CrateFiles, Release, Releases, RepoFacts};

use crate::reader::{AssetRef, Candidate, Listing, Refusal};

/// One downloaded asset: the bytes and their sha256 (hex), computed ONCE while the bytes were read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Downloaded {
    /// sha256 of the bytes, lower case hex.
    pub sha256: String,
    /// The bytes of the `.crate`.
    pub bytes: Vec<u8>,
}

/// The bounded download of one asset. The implementation owns the ceiling, the redirect rules and the hashing; a short or long body is a
/// failure of this asset (a named refusal), never a partial result.
#[async_trait]
pub trait AssetDownload: Send + Sync {
    /// # Errors
    /// The reason, in words, for the run report.
    async fn download(&self, repo: &RepoFacts, asset: &AssetRef) -> Result<Downloaded, String>;
}

/// What a valid attestation says about one asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// The signed transparency-log time of THIS asset's attestation (never the tagger date).
    pub time: u64,
    /// The workflow run that attested it (with its attempt).
    pub run_uri: String,
    /// The 40-hex commit of the signer workflow (it goes into the provenance of the class file).
    pub signer_commit: String,
}

/// Whether one downloaded asset has a valid attestation (signer, source ref, commit, digest: all floors behind this one question). This crate
/// has no implementation: the check is the sign kind's (verify), and until it exists the old tool's `gh attestation verify` stays there.
pub trait AttestationCheck: Send + Sync {
    /// # Errors
    /// The failed floor, in words, for the run report.
    fn attest(
        &self,
        candidate: &Candidate,
        asset: &AssetRef,
        downloaded: &Downloaded,
    ) -> Result<Checked, String>;
}

/// The releases of one run with their downloaded bytes, behind the traits of the pure library.
#[derive(Debug, Default)]
pub struct Collected {
    /// The releases with at least one attested asset.
    pub releases: Vec<Release>,
    /// What was left out.
    pub refusals: Vec<Refusal>,
    /// Every `(crate, version)` the organisation shipped.
    pub shipped: Vec<(String, String)>,
    files: BTreeMap<(String, String), Vec<u8>>,
    signers: BTreeMap<(String, String, String), String>,
}

impl Releases for Collected {
    fn all(&self) -> Vec<Release> {
        self.releases.clone()
    }
}

impl CrateFiles for Collected {
    fn bytes(&self, name: &str, version: &str) -> Option<Vec<u8>> {
        self.files
            .get(&(name.to_owned(), version.to_owned()))
            .cloned()
    }
}

impl Attestations for Collected {
    fn verified(&self, release: &Release, asset: &Asset) -> Result<String, String> {
        self.signers
            .get(&(
                release.repo.slug.clone(),
                release.tag.clone(),
                asset.name.clone(),
            ))
            .cloned()
            .ok_or_else(|| "the asset was never attested in this run".to_owned())
    }
}

/// Download and attest every asset of the candidates. The port's digest and the listed length are CHECKED here, never trusted. A refused
/// asset is named and left out; a release with no attested asset is no release. The same crate and version offered twice (two releases) is
/// refused for BOTH.
pub async fn collect<D: AssetDownload, A: AttestationCheck>(
    listing: Listing,
    downloads: &D,
    attest: &A,
) -> Collected {
    let mut out = Collected {
        refusals: listing.refusals,
        shipped: listing.shipped,
        ..Collected::default()
    };
    // every asset that passed, with its release: the same crate and version from two releases is refused for BOTH (never first wins)
    let mut passed: Vec<(usize, &AssetRef, Downloaded, Checked)> = Vec::new();
    for (n, candidate) in listing.candidates.iter().enumerate() {
        for asset in &candidate.assets {
            match one(candidate, asset, downloads, attest).await {
                Ok((downloaded, checked)) => passed.push((n, asset, downloaded, checked)),
                Err(why) => out.refuse(candidate, &asset.file, &why),
            }
        }
    }
    // twins are counted over the LISTED assets, not the ones that passed: if one twin fails its download, the other is still refused
    let mut count: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for candidate in &listing.candidates {
        for asset in &candidate.assets {
            *count
                .entry((asset.name.as_str(), candidate.version.as_str()))
                .or_default() += 1;
        }
    }
    let mut releases: BTreeMap<usize, Release> = BTreeMap::new();
    for (n, asset, downloaded, checked) in passed {
        let candidate = &listing.candidates[n];
        if count[&(asset.name.as_str(), candidate.version.as_str())] > 1 {
            out.refuse(
                candidate,
                &asset.file,
                "the same crate and version came twice",
            );
            continue;
        }
        let release = releases.entry(n).or_insert_with(|| Release {
            repo: candidate.repo.clone(),
            tag: candidate.tag.clone(),
            tag_commit: candidate.tag_commit.to_string(),
            attested_at: 0,
            assets: Vec::new(),
        });
        out.files.insert(
            (asset.name.clone(), candidate.version.clone()),
            downloaded.bytes,
        );
        out.signers.insert(
            (
                candidate.repo.slug.clone(),
                candidate.tag.clone(),
                asset.name.clone(),
            ),
            checked.signer_commit,
        );
        release.assets.push(Asset {
            name: asset.name.clone(),
            version: candidate.version.clone(),
            sha256: downloaded.sha256,
            attested_at: checked.time,
            run_uri: checked.run_uri,
        });
    }
    for mut release in releases.into_values() {
        release.attested_at = release
            .assets
            .iter()
            .map(|a| a.attested_at)
            .min()
            .unwrap_or(0);
        out.releases.push(release);
    }
    out
}

async fn one<D: AssetDownload, A: AttestationCheck>(
    candidate: &Candidate,
    asset: &AssetRef,
    downloads: &D,
    attest: &A,
) -> Result<(Downloaded, Checked), String> {
    let downloaded = downloads.download(&candidate.repo, asset).await?;
    // the port's answer is not trusted: the digest is computed here from the bytes, and the length must be the one the host listed
    if downloaded.bytes.len() as u64 != asset.size {
        return Err("the bytes are not as long as the host listed".into());
    }
    if fs_format_cargo_index::sha256_hex(&downloaded.bytes) != downloaded.sha256 {
        return Err("the digest of the port is not the digest of the bytes".into());
    }
    let checked = attest.attest(candidate, asset, &downloaded)?;
    Ok((downloaded, checked))
}

impl Collected {
    fn refuse(&mut self, candidate: &Candidate, file: &str, why: &str) {
        self.refusals.push(Refusal {
            repo: candidate.repo.slug.clone(),
            tag: candidate.tag.clone(),
            what: format!("{file}: {why}"),
        });
    }
}
