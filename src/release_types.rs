//! The values of the release listing: what one listing found, what it left out and why, and why it stopped.
//!
//! Pattern: Value objects.

use fs_format_cargo_index::RepoFacts;
use fs_module_git::CommitId;

/// Why a listing stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum CollectError {
    /// The host could not be asked (a failed call, the rate limit, no network): not a difference, the night does not count.
    CouldNotAsk(String),
    /// The host answered and the answer is an alarm or has the wrong shape (an empty organisation, no releases at all, a missing field).
    Red(String),
}

impl From<String> for CollectError {
    fn from(why: String) -> Self {
        Self::Red(why)
    }
}

impl std::fmt::Display for CollectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CouldNotAsk(why) | Self::Red(why) => f.write_str(why),
        }
    }
}

impl From<&str> for CollectError {
    fn from(why: &str) -> Self {
        Self::Red(why.to_owned())
    }
}

/// Something that got no row, with the floor that refused it (for the run report).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// `Owner/name`.
    pub repo: String,
    /// The tag (empty for a whole repo).
    pub tag: String,
    /// What was refused and why.
    pub what: String,
}

/// One `.crate` asset of a release, as the host lists it (not yet downloaded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetRef {
    /// The asset's file name.
    pub file: String,
    /// The host's id of the asset (the download path).
    pub id: u64,
    /// The crate name read from the file name and the tag's version.
    pub name: String,
    /// The size the host lists.
    pub size: u64,
}

/// A release that passed the shape floors (a live annotated tag of a commit on main, crate assets of the tag's shape).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The repository.
    pub repo: RepoFacts,
    /// The tag.
    pub tag: String,
    /// The version the tag names.
    pub version: String,
    /// The commit the annotated tag points to.
    pub tag_commit: CommitId,
    /// The assets to download, in the host's order.
    pub assets: Vec<AssetRef>,
}

/// What one listing found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// The releases to download and attest.
    pub candidates: Vec<Candidate>,
    /// What was left out.
    pub refusals: Vec<Refusal>,
    /// Every `(crate, version)` a release of an eligible tag listed as a crate asset of its tag's shape, downloaded or not: what the
    /// organisation shipped, for the check that no version is missing below one that has a row.
    pub shipped: Vec<(String, String)>,
}

impl Listing {
    pub(crate) fn refuse(&mut self, repo: &str, tag: &str, what: &str) {
        self.refusals.push(Refusal {
            repo: repo.into(),
            tag: tag.into(),
            what: what.into(),
        });
    }
}
