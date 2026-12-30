//! `GitHubReader`: the host's CI runs of a commit and its own head of a ref, over the two ports. Every call is counted; the budget the host
//! reports is kept and a floor stops the reads before the host does (`Pending`, never a bare 403); an `ETag` is sent back so an unchanged
//! answer (304) costs no budget; a list the host cut is `Pending(Incomplete)`, never a shorter list.
//!
//! Pattern: Proxy (counting, conditional) over the HTTP port, Template Method for one read (budget, get, status, parse).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use fs_core_time::Utc;
use fs_module_git::{
    Answer, CiJob, CiRun, CiScope, CommitId, Cost, HostCiRead, HostRefusal, HostRepo, Pending,
    PendingWhy, RefName, RemoteRead, RemoteRef, is_branch_or_tag,
};
use serde_json::Value;

use crate::encode::{encode, encode_path};
use crate::map;
use fs_core_connections::{HttpGet, Response, UnreachableReason, check_entity_tag};

use crate::ports::Clock;

/// The most answers the cache holds (it is emptied when it is full: a bound, not a policy).
const MAX_CACHED: usize = 256;
/// The most runs and jobs one page holds (the page size asked for).
const PAGE: usize = 100;

/// Why a read stopped before it had its facts.
enum Stop {
    Pending(Pending),
    Refused(HostRefusal),
}

/// The instant the host said to wait for (its reset, seconds since the epoch).
fn until(reset: Option<i64>) -> Option<Utc> {
    reset
        .and_then(|s| s.checked_mul(1000))
        .map(Utc::from_millis)
}

fn pending(why: PendingWhy, reset: Option<i64>) -> Stop {
    Stop::Pending(Pending {
        why,
        until: until(reset),
    })
}

/// The host's list holds fewer entries than its own total (it cut the list), or gave no total.
fn cut(total: Option<u64>, got: usize) -> bool {
    !total.is_some_and(|n| usize::try_from(n).is_ok_and(|n| n <= got))
}

/// The GitHub kind.
pub struct GitHubReader<H, C> {
    http: H,
    clock: C,
    /// The account the HTTP port speaks for: part of every cache key, so one account's answer is never served to another.
    account: String,
    floor: u32,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    remaining: Option<u32>,
    reset: Option<i64>,
    cache: HashMap<String, (String, Vec<u8>)>,
}

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
    /// A reader that stops when the host's reported remaining budget is under `floor`.
    #[must_use]
    pub fn new(http: H, clock: C, account: &str, floor: u32) -> Self {
        Self {
            http,
            clock,
            account: account.to_owned(),
            floor,
            state: Mutex::new(State::default()),
        }
    }

    /// One counted GET, as a JSON value.
    async fn fetch(&self, path: &str, calls: &mut u32) -> Result<Value, Stop> {
        let key = format!("{}|{path}", self.account);
        let (known, floor_reset) = {
            let state = self
                .state
                .lock()
                .map_err(|_| pending(PendingWhy::UnreachableForNow, None))?;
            if state.remaining.is_some_and(|r| r < self.floor) {
                return Err(pending(PendingWhy::BudgetLow, state.reset));
            }
            (
                // an entity tag is sent back only when it passes the check of the port (a stored one that does not is not sent)
                state
                    .cache
                    .get(&key)
                    .map(|(etag, _)| etag.clone())
                    .filter(|etag| check_entity_tag(etag).is_ok()),
                state.reset,
            )
        };
        *calls += 1;
        let answer = self
            .http
            .get(path, known.as_deref())
            .await
            .map_err(|e| match e.reason() {
                // a refused lease is not a matter of waiting
                UnreachableReason::LeaseRefused => Stop::Refused(HostRefusal::Forbidden),
                _ => pending(PendingWhy::UnreachableForNow, None),
            })?;
        if let Ok(mut state) = self.state.lock() {
            state.remaining = answer.remaining().or(state.remaining);
            state.reset = answer.reset().or(state.reset);
        }
        let body = self.body_of(&key, &answer, floor_reset)?;
        serde_json::from_slice(&body).map_err(|_| pending(PendingWhy::UnreachableForNow, None))
    }

    /// The body of an answer by its status; a 304 gives the cached body of the key.
    fn body_of(&self, key: &str, answer: &Response, reset: Option<i64>) -> Result<Vec<u8>, Stop> {
        let reset = answer.reset().or(reset);
        match answer.status() {
            200 => {
                if let (Some(etag), Ok(mut state)) = (answer.etag(), self.state.lock()) {
                    if state.cache.len() >= MAX_CACHED {
                        state.cache.clear();
                    }
                    state
                        .cache
                        .insert(key.to_owned(), (etag.to_owned(), answer.body().to_vec()));
                }
                Ok(answer.body().to_vec())
            }
            304 => self
                .state
                .lock()
                .ok()
                .and_then(|state| state.cache.get(key).map(|(_, body)| body.clone()))
                .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None)),
            404 => Err(Stop::Refused(HostRefusal::NotFound)),
            429 => Err(pending(PendingWhy::RateLimited, reset)),
            403 if answer.retry_after().is_some() || answer.remaining() == Some(0) => {
                Err(pending(PendingWhy::RateLimited, reset))
            }
            401 | 403 => Err(Stop::Refused(HostRefusal::Forbidden)),
            // a redirect (3xx) is a status, never followed, and every other status: the answer is not usable now
            _ => Err(pending(PendingWhy::UnreachableForNow, None)),
        }
    }

    /// The open answer of a finished read: facts with the clock and the counted calls, or why not.
    fn settle<T>(&self, result: Result<T, Stop>, calls: u32) -> Answer<T> {
        match result {
            Ok(value) => Answer::Facts {
                value,
                read_at: self.clock.now(),
                cost: Cost(calls),
            },
            Err(Stop::Pending(p)) => Answer::Pending(p),
            Err(Stop::Refused(r)) => Answer::Refused(r),
        }
    }

    async fn runs_of(
        &self,
        repo: &HostRepo,
        commit: &CommitId,
        scope: &CiScope,
        calls: &mut u32,
    ) -> Result<Vec<CiRun>, Stop> {
        let mut path = format!("/repos/{repo}/actions/runs?head_sha={commit}&per_page={PAGE}");
        if let CiScope::OnBranch(branch) = scope {
            let short = branch.as_str().trim_start_matches("refs/heads/");
            path.push_str("&branch=");
            path.push_str(&encode(short));
        }
        let list = self.fetch(&path, calls).await?;
        let runs = list
            .get("workflow_runs")
            .and_then(Value::as_array)
            .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None))?;
        if cut(list.get("total_count").and_then(Value::as_u64), runs.len()) {
            return Err(pending(PendingWhy::Incomplete, None));
        }
        let mut out = Vec::new();
        for raw in runs {
            let Some(id) = raw.get("id").and_then(Value::as_u64) else {
                return Err(pending(PendingWhy::UnreachableForNow, None));
            };
            // Only a run of ANOTHER commit is no fact of this question. Any other field that is missing or odd (a completed run without a
            // conclusion, an unknown status, no head repository) makes the WHOLE answer pending: a red run must never vanish from the list.
            match raw.get("head_sha").and_then(Value::as_str) {
                Some(sha) if sha != commit.as_str() => continue,
                Some(_) => {}
                None => return Err(pending(PendingWhy::UnreachableForNow, None)),
            }
            let jobs = self.jobs_of(repo, id, calls).await?;
            let run = map::run(raw, commit, jobs)
                .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None))?;
            let wanted = match scope {
                CiScope::AnyBranchOf(prefix) => run.branch.is_under(prefix),
                _ => true,
            };
            if wanted {
                out.push(run);
            }
        }
        Ok(out)
    }

    async fn jobs_of(&self, repo: &HostRepo, id: u64, calls: &mut u32) -> Result<Vec<CiJob>, Stop> {
        let path = format!("/repos/{repo}/actions/runs/{id}/jobs?filter=latest&per_page={PAGE}");
        let list = self.fetch(&path, calls).await?;
        let jobs = list
            .get("jobs")
            .and_then(Value::as_array)
            .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None))?;
        if cut(list.get("total_count").and_then(Value::as_u64), jobs.len()) {
            return Err(pending(PendingWhy::Incomplete, None));
        }
        jobs.iter()
            .map(|j| map::job(j).ok_or_else(|| pending(PendingWhy::UnreachableForNow, None)))
            .collect()
    }
}

#[async_trait]
impl<H: HttpGet, C: Clock> HostCiRead for GitHubReader<H, C> {
    async fn runs(
        &self,
        repo: &HostRepo,
        commit: &CommitId,
        scope: &CiScope,
    ) -> Answer<Vec<CiRun>> {
        let mut calls = 0;
        let result = self.runs_of(repo, commit, scope, &mut calls).await;
        self.settle(result, calls)
    }

    async fn ref_of(&self, repo: &HostRepo, r: &RefName) -> Answer<CommitId> {
        let mut calls = 0;
        let path = format!(
            "/repos/{repo}/git/ref/{}",
            encode_path(r.as_str().trim_start_matches("refs/"))
        );
        let result = match self.fetch(&path, &mut calls).await {
            Ok(v) => {
                let object = v.get("object");
                let sha = object.and_then(|o| o.get("sha")).and_then(Value::as_str);
                let is_commit =
                    object.and_then(|o| o.get("type")).and_then(Value::as_str) == Some("commit");
                match (sha.map(CommitId::new), is_commit) {
                    (Some(Ok(id)), true) => Ok(id),
                    _ => Err(Stop::Refused(HostRefusal::NotFound)),
                }
            }
            Err(stop) => Err(stop),
        };
        self.settle(result, calls)
    }
}

#[path = "releases.rs"]
mod releases;
pub use releases::{AssetRef, Candidate, CollectError, Listing, MAX_CRATE_BYTES, ORG, Refusal};

impl<H: HttpGet, C: Clock> GitHubReader<H, C> {
    /// `None` only when the repository exists and the ref does not: a 404 of the ref is asked again against the repository, because the
    /// host answers 404 for both and "the repository is gone" must never read as "the tag is free".
    async fn remote_ref_of(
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

    fn object_of(value: &Value) -> Result<(CommitId, String), Stop> {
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
