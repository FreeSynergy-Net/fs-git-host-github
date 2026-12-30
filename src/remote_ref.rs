//! `GitHubReader` as a `git.remote` kind: what the host says a branch or a tag points at, by the exact ref and, for an annotated tag, the
//! tag object (peeled ONE level). Child module of the reader: it uses the reader's one counted GET.
//!
//! Pattern: Strategy (a kind behind `RemoteRead`) over the reader's Template Method for one read.

use async_trait::async_trait;
use fs_core_connections::HttpGet;
use fs_module_git::{
    Answer, CommitId, HostRefusal, HostRepo, PendingWhy, RefName, RemoteRead, RemoteRef,
    is_branch_or_tag,
};
use serde_json::Value;

use super::{GitHubReader, Stop, pending};
use crate::encode::encode_path;
use crate::ports::Clock;

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
    /// `None` only when the repository exists and the ref does not: a 404 of the ref is asked again against the repository, because the
    /// host answers 404 for both and "the repository is gone" must never read as "the tag is free".
    pub(super) async fn remote_ref_of(
        &self,
        repo: &HostRepo,
        full_ref: &RefName,
        calls: &mut u32,
    ) -> Result<Option<RemoteRef>, Stop> {
        let path = format!(
            "/repos/{repo}/git/ref/{}",
            encode_path(full_ref.as_str().trim_start_matches("refs/"))
        );
        let found = match self.fetch(&path, calls).await {
            Ok(value) => value,
            Err(Stop::Refused(HostRefusal::NotFound)) => {
                self.fetch(&format!("/repos/{repo}"), calls).await?;
                return Ok(None);
            }
            Err(other) => return Err(other),
        };
        // Only the EXACT single ref counts: a list (the host's answer for a prefix) or an object that names another ref is never a match.
        if found.get("ref").and_then(Value::as_str) != Some(full_ref.as_str()) {
            return Err(pending(PendingWhy::UnreachableForNow, None));
        }
        let (sha, kind) = Self::object_of(&found)?;
        match kind.as_str() {
            "commit" => Ok(Some(RemoteRef::Commit(sha))),
            "tag" => {
                let tag = self
                    .fetch(&format!("/repos/{repo}/git/tags/{sha}"), calls)
                    .await?;
                match Self::object_of(&tag)? {
                    (commit, kind) if kind == "commit" => {
                        Ok(Some(RemoteRef::AnnotatedTag { tag: sha, commit }))
                    }
                    _ => Ok(Some(RemoteRef::Other)),
                }
            }
            _ => Ok(Some(RemoteRef::Other)),
        }
    }

    pub(super) fn object_of(value: &Value) -> Result<(CommitId, String), Stop> {
        let object = value.get("object");
        let sha = object.and_then(|o| o.get("sha")).and_then(Value::as_str);
        let kind = object.and_then(|o| o.get("type")).and_then(Value::as_str);
        match (sha.map(CommitId::new), kind) {
            (Some(Ok(id)), Some(kind)) => Ok((id, kind.to_owned())),
            _ => Err(pending(PendingWhy::UnreachableForNow, None)),
        }
    }
}

#[async_trait]
impl<H: HttpGet, C: Clock> RemoteRead for GitHubReader<H, C> {
    async fn remote_ref(&self, to: &HostRepo, full_ref: &RefName) -> Answer<Option<RemoteRef>> {
        if !is_branch_or_tag(full_ref) {
            return Answer::Refused(HostRefusal::NotFound);
        }
        let mut calls = 0;
        let result = self.remote_ref_of(to, full_ref, &mut calls).await;
        self.settle(result, calls)
    }
}
