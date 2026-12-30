//! The fake port and the fixtures of the reader rows.
//!
//! Pattern: Test fixture.

#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use fs_core_connections::{
    GetOptions, HttpGet, MOVED_STATUSES, ServiceEndpoint, Sink, Streamed, Unreachable,
    UnreachableReason,
};
use fs_core_time::Utc;
use fs_git_host_github::{Clock, GitHubReader};
use fs_module_git::{Answer, CiScope, CommitId, HostCiRead, HostRepo};

pub const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[derive(Default)]
pub struct Fake {
    pub routes: Mutex<HashMap<String, VecDeque<Canned>>>,
    pub seen: Mutex<Vec<(String, Option<String>)>>,
}

impl Fake {
    pub fn with(self, path: &str, response: Canned) -> Self {
        self.routes
            .lock()
            .expect("lock")
            .entry(path.to_owned())
            .or_default()
            .push_back(response);
        self
    }
}

/// One scripted answer of the fake host: a status, a body and the headers the reader reads.
pub struct Canned {
    status: u16,
    body: Vec<u8>,
    etag: Option<String>,
    remaining: Option<u32>,
    reset: Option<i64>,
    retry_after: Option<u64>,
    location: Option<String>,
}

impl Canned {
    pub fn with_location(mut self, location: &str) -> Self {
        self.location = Some(location.to_owned());
        self
    }

    pub fn with_etag(mut self, etag: &str) -> Result<Self, Unreachable> {
        fs_core_connections::check_entity_tag(etag)?;
        self.etag = Some(etag.to_owned());
        Ok(self)
    }

    pub fn with_remaining(mut self, remaining: u32) -> Self {
        self.remaining = Some(remaining);
        self
    }

    pub fn with_reset(mut self, reset: i64) -> Self {
        self.reset = Some(reset);
        self
    }

    pub fn with_retry_after(mut self, seconds: u64) -> Self {
        self.retry_after = Some(seconds);
        self
    }

    fn head(&self) -> Result<Streamed, Unreachable> {
        let mut head = if self.status == 304 {
            Streamed::not_modified()
        } else if MOVED_STATUSES.contains(&self.status) {
            let place = ServiceEndpoint::parse(
                self.location
                    .as_deref()
                    .unwrap_or("https://objects.example.org/x"),
            )
            .expect("endpoint");
            Streamed::moved(self.status, place)?
        } else {
            Streamed::body(self.status, self.body.len() as u64)?
        };
        if let Some(etag) = &self.etag {
            head = head.with_etag(etag)?;
        }
        if let Some(remaining) = self.remaining {
            head = head.with_remaining(remaining);
        }
        if let Some(reset) = self.reset {
            head = head.with_reset(reset);
        }
        if let Some(seconds) = self.retry_after {
            head = head.with_retry_after(seconds);
        }
        Ok(head)
    }
}

#[async_trait]
impl HttpGet for &Fake {
    async fn get_into(
        &self,
        path: &str,
        _: GetOptions,
        if_none_match: Option<&str>,
        sink: &mut Sink<'_>,
    ) -> Result<Streamed, Unreachable> {
        self.seen
            .lock()
            .expect("lock")
            .push((path.to_owned(), if_none_match.map(str::to_owned)));
        let canned = self
            .routes
            .lock()
            .expect("lock")
            .get_mut(path)
            .and_then(VecDeque::pop_front)
            .ok_or(Unreachable::new(UnreachableReason::Network))?;
        let head = canned.head()?;
        if !canned.body.is_empty() {
            sink(&canned.body).map_err(|_| Unreachable::new(UnreachableReason::Stopped))?;
        }
        Ok(head)
    }
}

pub struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> Utc {
        Utc::from_millis(1_000)
    }
}

pub fn ok(body: &str) -> Canned {
    canned(200, body.as_bytes().to_vec())
}

/// An answer without a body.
pub fn bare(status: u16) -> Canned {
    canned(status, Vec::new())
}

fn canned(status: u16, body: Vec<u8>) -> Canned {
    Canned {
        status,
        body,
        etag: None,
        remaining: None,
        reset: None,
        retry_after: None,
        location: None,
    }
}

pub fn repo() -> HostRepo {
    HostRepo::new("FreeSynergy-Net", "rows").expect("repo")
}

pub fn commit() -> CommitId {
    CommitId::new(SHA).expect("id")
}

pub const RUNS: &str = "/repos/FreeSynergy-Net/rows/actions/runs?head_sha=0123456789abcdef0123456789abcdef01234567&per_page=100";

pub fn run_json(id: u64, event: &str, head_repo: &str, sha: &str) -> String {
    format!(
        r#"{{"id":{id},"name":"check","path":".github/workflows/check.yml","event":"{event}","head_branch":"main","head_sha":"{sha}","run_attempt":2,"status":"completed","conclusion":"success","head_repository":{{"full_name":"{head_repo}"}}}}"#
    )
}

pub fn list(runs: &[String], total: usize) -> String {
    format!(
        r#"{{"total_count":{total},"workflow_runs":[{}]}}"#,
        runs.join(",")
    )
}

pub fn jobs_path(id: u64) -> String {
    format!("/repos/FreeSynergy-Net/rows/actions/runs/{id}/jobs?filter=latest&per_page=100")
}

pub const JOBS: &str = r#"{"total_count":2,"jobs":[{"name":"check","status":"completed","conclusion":"success"},{"name":"windows","status":"in_progress"}]}"#;

pub fn reader(fake: &Fake, floor: u32) -> GitHubReader<&Fake, Fixed> {
    GitHubReader::new(fake, Fixed, "the-account", floor)
}

pub fn runs(r: &GitHubReader<&Fake, Fixed>) -> Answer<Vec<fs_module_git::CiRun>> {
    futures::executor::block_on(r.runs(&repo(), &commit(), &CiScope::AnyEvent))
}
