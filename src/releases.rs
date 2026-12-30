//! The release listing of the organisation behind the registry index writer (`fs-format-cargo-index`): every repository, its releases, the
//! annotated tag of each release and whether the tag's commit is on main, as CANDIDATES. Nothing is downloaded or attested here: those two
//! steps are ports of the next step (a bounded download and the attestation check), so this listing runs on the budgeted reader alone.
//!
//! Every failure of the host fails the whole run (`CouldNotAsk`): there is never a partial list. A refusal of one release is NAMED and leaves
//! only that release out. Paging reads until a page is short: a page that fails stops the run, and so does a listing that never ends.
//!
//! Pattern: Facade over the reader's one counted GET (budget, entity tag, 304) with Value objects for the result.

use fs_core_connections::HttpGet;
use fs_format_cargo_index::RepoFacts;
use fs_module_git::{CommitId, HostRefusal, PendingWhy, RefName, RemoteRef};
use serde_json::Value;

use super::{GitHubReader, Stop, pending};
use crate::ports::Clock;
use crate::release_words::{crate_name, flag, split_tag, text, valid_slug};

/// The organisation whose repositories are listed (a floor in code).
pub const ORG: &str = "FreeSynergy-Net";
/// The page size asked for.
const PER_PAGE: usize = 100;
/// The most pages of one listing (a listing that never ends is an error, not a long run).
const MAX_PAGES: usize = 200;
/// The most bytes a `.crate` asset may have (a floor, the same as the old tool).
pub const MAX_CRATE_BYTES: u64 = 10 * 1024 * 1024;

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

impl From<Stop> for CollectError {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Pending(p) => Self::CouldNotAsk(p.why.code().to_owned()),
            Stop::Refused(r) => Self::Red(r.code().to_owned()),
        }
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
    fn refuse(&mut self, repo: &str, tag: &str, what: &str) {
        self.refusals.push(Refusal {
            repo: repo.into(),
            tag: tag.into(),
            what: what.into(),
        });
    }
}

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
    /// All pages of a list path (`...?per_page=100`), read until a page is short.
    async fn pages(&self, base: &str, calls: &mut u32) -> Result<Vec<Value>, Stop> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let value = self.fetch(&format!("{base}&page={page}"), calls).await?;
            let items = value
                .as_array()
                .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None))?;
            let short = items.len() < PER_PAGE;
            all.extend(items.iter().cloned());
            if short {
                return Ok(all);
            }
        }
        Err(pending(PendingWhy::Incomplete, None))
    }

    /// Lists every release of every repository of the organisation, with the tag check and the main check.
    ///
    /// # Errors
    /// [`CollectError::CouldNotAsk`] for any failed or budget-stopped call, [`CollectError::Red`] for an alarm or a wrong shape: there is no
    /// partial listing. A refused release is NOT an error: it is in [`Listing::refusals`].
    pub async fn list_releases(&self) -> Result<Listing, CollectError> {
        let mut calls = 0;
        let mut out = Listing::default();
        let repos = self
            .pages(
                &format!("/orgs/{ORG}/repos?per_page={PER_PAGE}&type=all"),
                &mut calls,
            )
            .await?;
        if repos.is_empty() {
            return Err(CollectError::Red(format!(
                "the org {ORG} lists no repos: an alarm, not an empty index"
            )));
        }
        let mut seen = 0_usize;
        for repo in &repos {
            let slug = text(repo, "full_name")?.to_owned();
            if !valid_slug(&slug) {
                return Err(format!("{slug:?} is not a repo of {ORG}").into());
            }
            let facts = RepoFacts {
                slug: slug.clone(),
                id: repo
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("a repo has no numeric id")?,
                fork: flag(repo, "fork")?,
                archived: flag(repo, "archived")?,
            };
            if facts.fork || facts.archived {
                out.refuse(&slug, "", "a fork or an archived repo gets no row");
                continue;
            }
            let releases = self
                .pages(
                    &format!("/repos/{slug}/releases?per_page={PER_PAGE}"),
                    &mut calls,
                )
                .await?;
            for release in &releases {
                seen += 1;
                self.one_release(&facts, release, &mut out, &mut calls)
                    .await?;
            }
        }
        if seen == 0 {
            return Err(CollectError::Red(format!(
                "the org {ORG} has no releases at all: an alarm, not an empty index"
            )));
        }
        Ok(out)
    }

    async fn one_release(
        &self,
        facts: &RepoFacts,
        release: &Value,
        out: &mut Listing,
        calls: &mut u32,
    ) -> Result<(), CollectError> {
        let slug = facts.slug.as_str();
        let tag = text(release, "tag_name")?.to_owned();
        let crates: Vec<&Value> = release
            .get("assets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|a| {
                a.get("name").and_then(Value::as_str).is_some_and(|n| {
                    std::path::Path::new(n)
                        .extension()
                        .is_some_and(|e| e == "crate")
                })
            })
            .collect();
        if crates.is_empty() {
            return Ok(());
        }
        // our release step publishes every library release as a GitHub pre-release: that flag decides nothing; a draft and a SemVer
        // pre-release version (`-` in the version) get no row
        if flag(release, "draft")? {
            out.refuse(slug, &tag, "a draft gets no row");
            return Ok(());
        }
        let Some((tag_crate, version)) = split_tag(&tag) else {
            out.refuse(
                slug,
                &tag,
                "the tag is not v<version> or <crate>-v<version>",
            );
            return Ok(());
        };
        if version.contains('-') {
            out.refuse(slug, &tag, "a SemVer pre-release version gets no row");
            return Ok(());
        }
        // what the tag shipped is known before anything can refuse it: a gap shows below a higher row
        out.shipped.extend(crates.iter().filter_map(|asset| {
            let file = asset.get("name").and_then(Value::as_str)?;
            let name = crate_name(file, version).filter(|n| tag_crate.is_none_or(|c| c == n))?;
            Some((name, version.to_owned()))
        }));
        let commit = match self.annotated_commit(slug, &tag, calls).await? {
            Ok(commit) => commit,
            Err(why) => {
                out.refuse(slug, &tag, why);
                return Ok(());
            }
        };
        if !self.on_main(slug, &commit, calls).await? {
            out.refuse(slug, &tag, "the tag commit is not on main");
            return Ok(());
        }
        let mut assets = Vec::new();
        for asset in crates {
            let file = text(asset, "name")?;
            let Some(name) = crate_name(file, version).filter(|n| tag_crate.is_none_or(|c| c == n))
            else {
                out.refuse(
                    slug,
                    &tag,
                    &format!("{file}: not <crate>-{version}.crate of this tag"),
                );
                continue;
            };
            let size = asset.get("size").and_then(Value::as_u64);
            let Some(size) = size.filter(|size| *size <= MAX_CRATE_BYTES) else {
                out.refuse(slug, &tag, &format!("{file}: no size, or over the cap"));
                continue;
            };
            let id = asset
                .get("id")
                .and_then(Value::as_u64)
                .ok_or("an asset has no id")?;
            assets.push(AssetRef {
                file: file.to_owned(),
                id,
                name,
                size,
            });
        }
        if !assets.is_empty() {
            out.candidates.push(Candidate {
                repo: facts.clone(),
                version: version.to_owned(),
                tag: tag.clone(),
                tag_commit: commit,
                assets,
            });
        }
        Ok(())
    }

    /// The commit an ANNOTATED tag points to; `Err(Err(why))` is a named refusal (lightweight tag, a tag of a tag, a tag of a tree).
    async fn annotated_commit(
        &self,
        slug: &str,
        tag: &str,
        calls: &mut u32,
    ) -> Result<Result<CommitId, &'static str>, CollectError> {
        let repo = fs_module_git::HostRepo::new(ORG, slug.trim_start_matches("FreeSynergy-Net/"))
            .map_err(|_| format!("{slug:?} is not a repo of {ORG}"))?;
        let name = RefName::full(&format!("refs/tags/{tag}"))
            .map_err(|_| format!("{tag:?} is not a tag name"))?;
        match self.remote_ref_of(&repo, &name, calls).await {
            Ok(Some(RemoteRef::AnnotatedTag { commit, .. })) => Ok(Ok(commit)),
            Ok(Some(RemoteRef::Commit(_))) => Ok(Err("the tag is not annotated")),
            Ok(Some(_)) => Ok(Err("the tag does not point to a commit")),
            // the release lists a tag the host has no ref for: the host contradicts itself
            Ok(None) | Err(Stop::Refused(HostRefusal::NotFound)) => {
                Ok(Err("the release names a tag the host does not have"))
            }
            Err(stop) => Err(stop.into()),
        }
    }

    /// Is the commit on main? `compare/<commit>...heads/main` says `ahead` or `identical` when it is; `behind` and `diverged` say it is NOT.
    async fn on_main(
        &self,
        slug: &str,
        commit: &CommitId,
        calls: &mut u32,
    ) -> Result<bool, CollectError> {
        let answer = self
            .fetch(
                &format!("/repos/{slug}/compare/{commit}...heads/main"),
                calls,
            )
            .await?;
        Ok(matches!(text(&answer, "status")?, "ahead" | "identical"))
    }
}
