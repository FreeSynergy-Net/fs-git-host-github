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
    PendingWhy, RefName,
};
use serde_json::Value;

use crate::encode::{encode, encode_path};
use crate::map;
use fs_core_connections::{
    HttpGet, Outcome, Response, UnreachableReason, check_entity_tag, get_buffered,
};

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
        let answer = get_buffered(&self.http, path, known.as_deref())
            .await
            .map_err(|e| match e.reason() {
                // a refused lease is not a matter of waiting
                UnreachableReason::LeaseRefused => Stop::Refused(HostRefusal::Forbidden),
                _ => pending(PendingWhy::UnreachableForNow, None),
            })?;
        if let Ok(mut state) = self.state.lock() {
            state.remaining = answer.head().remaining().or(state.remaining);
            state.reset = answer.head().reset().or(state.reset);
        }
        let body = self.body_of(&key, &answer, floor_reset)?;
        serde_json::from_slice(&body).map_err(|_| pending(PendingWhy::UnreachableForNow, None))
    }

    /// The body of an answer by its status; a 304 gives the cached body of the key.
    fn body_of(&self, key: &str, answer: &Response, reset: Option<i64>) -> Result<Vec<u8>, Stop> {
        let head = answer.head();
        let reset = head.reset().or(reset);
        match (answer.outcome(), answer.status()) {
            // a move is an answer, never followed: nothing here is usable now
            (Outcome::Moved { .. }, _) => Err(pending(PendingWhy::UnreachableForNow, None)),
            (Outcome::NotModified, _) => self
                .state
                .lock()
                .ok()
                .and_then(|state| state.cache.get(key).map(|(_, body)| body.clone()))
                .ok_or_else(|| pending(PendingWhy::UnreachableForNow, None)),
            (_, 200) => {
                if let (Some(etag), Ok(mut state)) = (head.etag(), self.state.lock()) {
                    if state.cache.len() >= MAX_CACHED {
                        state.cache.clear();
                    }
                    state
                        .cache
                        .insert(key.to_owned(), (etag.to_owned(), answer.body().to_vec()));
                }
                Ok(answer.body().to_vec())
            }
            (_, 404) => Err(Stop::Refused(HostRefusal::NotFound)),
            (_, 429) => Err(pending(PendingWhy::RateLimited, reset)),
            (_, 403) if head.retry_after().is_some() || head.remaining() == Some(0) => {
                Err(pending(PendingWhy::RateLimited, reset))
            }
            (_, 401 | 403) => Err(Stop::Refused(HostRefusal::Forbidden)),
            // every other status: the answer is not usable now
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
pub use crate::release_types::{AssetRef, Candidate, CollectError, Listing, Refusal};
pub use releases::{MAX_CRATE_BYTES, ORG};

#[path = "release_facts.rs"]
mod release_facts;
#[path = "remote_ref.rs"]
mod remote_ref;
