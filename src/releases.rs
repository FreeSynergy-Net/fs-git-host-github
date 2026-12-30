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

use serde_json::Value;

use super::{GitHubReader, Stop};
use crate::ports::Clock;
use crate::release_types::{AssetRef, Candidate, CollectError, Listing};
use crate::release_words::{crate_name, flag, split_tag, text, valid_slug};

/// The organisation whose repositories are listed (a floor in code).
pub const ORG: &str = "FreeSynergy-Net";
/// The page size asked for.
pub(super) const PER_PAGE: usize = 100;
/// The most pages of one listing (a listing that never ends is an error, not a long run).
pub(super) const MAX_PAGES: usize = 200;
/// The most bytes a `.crate` asset may have (a floor, the same as the old tool).
pub const MAX_CRATE_BYTES: u64 = 10 * 1024 * 1024;

impl From<Stop> for CollectError {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Pending(p) => Self::CouldNotAsk(p.why.code().to_owned()),
            Stop::Refused(r) => Self::Red(r.code().to_owned()),
        }
    }
}

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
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
}
