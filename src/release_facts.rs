//! What the host says about one release tag and one list: the pages of a list, the commit of an annotated tag, whether a commit is on main.
//! Child module of the reader: it uses the reader's one counted GET.
//!
//! Pattern: Template Method steps of the release listing.

use fs_core_connections::HttpGet;
use fs_module_git::{CommitId, HostRefusal, PendingWhy, RefName, RemoteRef};
use serde_json::Value;

use super::releases::{MAX_PAGES, ORG};
use super::{GitHubReader, Stop, pending};
use crate::ports::Clock;
use crate::release_types::CollectError;
use crate::release_words::text;

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
    /// All pages of a list path (`...?per_page=100`), read until an EMPTY page (a short page may sit in the middle: it ends nothing).
    pub(super) async fn pages(&self, base: &str, calls: &mut u32) -> Result<Vec<Value>, Stop> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let value = self.fetch(&format!("{base}&page={page}"), calls).await?;
            let items = value
                .as_array()
                .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None))?;
            // A short page is NOT the end (the host may serve one in the middle): only an EMPTY page ends the list.
            if items.is_empty() {
                return Ok(all);
            }
            all.extend(items.iter().cloned());
        }
        Err(pending(PendingWhy::Incomplete, None))
    }

    /// The commit an ANNOTATED tag points to; `Err(Err(why))` is a named refusal (lightweight tag, a tag of a tag, a tag of a tree).
    pub(super) async fn annotated_commit(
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
    pub(super) async fn on_main(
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
