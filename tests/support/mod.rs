//! The fake port and the fixtures of the reader rows.
//!
//! Pattern: Test fixture.

#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use fs_core_connections::{HttpGet, Response, Unreachable, UnreachableReason};
use fs_git_host_github::{Clock, GitHubReader};
use fs_kernel_types::Utc;
use fs_module_git::{Answer, CiScope, CommitId, HostCiRead, HostRepo};

pub const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[derive(Default)]
pub struct Fake {
    pub routes: Mutex<HashMap<String, VecDeque<Response>>>,
    pub seen: Mutex<Vec<(String, Option<String>)>>,
}

impl Fake {
    pub fn with(self, path: &str, response: Response) -> Self {
        self.routes
            .lock()
            .expect("lock")
            .entry(path.to_owned())
            .or_default()
            .push_back(response);
        self
    }
}

#[async_trait]
impl HttpGet for &Fake {
    async fn get(&self, path: &str, if_none_match: Option<&str>) -> Result<Response, Unreachable> {
        self.seen
            .lock()
            .expect("lock")
            .push((path.to_owned(), if_none_match.map(str::to_owned)));
        self.routes
            .lock()
            .expect("lock")
            .get_mut(path)
            .and_then(VecDeque::pop_front)
            .ok_or(Unreachable::new(UnreachableReason::Network))
    }
}

pub struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> Utc {
        Utc::from_millis(1_000)
    }
}

pub fn ok(body: &str) -> Response {
    Response::new(200, body.as_bytes().to_vec()).expect("a body within the bound")
}

/// An answer without a body.
pub fn bare(status: u16) -> Response {
    Response::new(status, Vec::new()).expect("an empty body")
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
