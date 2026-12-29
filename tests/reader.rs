//! `GitHubReader` against a fake HTTP port: the facts of a run, a fork's run, an unknown event, a cut list, the host's refusals, the
//! budget floor, the conditional read and the host's own head of a ref.
//!
//! Intended mutants: an unknown event read as `Push`; a cut list returned as a shorter list; a 304 that costs a call or loses the body;
//! the floor ignored.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use fs_git_host_github::{Clock, GitHubReader, HttpGet, Response, Unreachable};
use fs_kernel_types::Utc;
use fs_module_git::{
    Answer, CiEvent, CiScope, CiState, CommitId, HostCiRead, HostRefusal, HostRepo, Outcome,
    PendingWhy, RefName,
};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[derive(Default)]
struct Fake {
    routes: Mutex<HashMap<String, VecDeque<Response>>>,
    seen: Mutex<Vec<(String, Option<String>)>>,
}

impl Fake {
    fn with(self, path: &str, response: Response) -> Self {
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
            .ok_or(Unreachable)
    }
}

struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> Utc {
        Utc::from_millis(1_000)
    }
}

fn ok(body: &str) -> Response {
    Response {
        status: 200,
        body: body.as_bytes().to_vec(),
        ..Response::default()
    }
}

fn repo() -> HostRepo {
    HostRepo::new("FreeSynergy-Net", "rows").expect("repo")
}

fn commit() -> CommitId {
    CommitId::new(SHA).expect("id")
}

const RUNS: &str = "/repos/FreeSynergy-Net/rows/actions/runs?head_sha=0123456789abcdef0123456789abcdef01234567&per_page=100";

fn run_json(id: u64, event: &str, head_repo: &str, sha: &str) -> String {
    format!(
        r#"{{"id":{id},"name":"check","path":".github/workflows/check.yml","event":"{event}","head_branch":"main","head_sha":"{sha}","run_attempt":2,"status":"completed","conclusion":"success","head_repository":{{"full_name":"{head_repo}"}}}}"#
    )
}

fn list(runs: &[String], total: usize) -> String {
    format!(
        r#"{{"total_count":{total},"workflow_runs":[{}]}}"#,
        runs.join(",")
    )
}

fn jobs_path(id: u64) -> String {
    format!("/repos/FreeSynergy-Net/rows/actions/runs/{id}/jobs?filter=latest&per_page=100")
}

const JOBS: &str = r#"{"total_count":2,"jobs":[{"name":"check","status":"completed","conclusion":"success"},{"name":"windows","status":"in_progress"}]}"#;

fn reader(fake: &Fake, floor: u32) -> GitHubReader<&Fake, Fixed> {
    GitHubReader::new(fake, Fixed, "the-account", floor)
}

fn runs(r: &GitHubReader<&Fake, Fixed>) -> Answer<Vec<fs_module_git::CiRun>> {
    futures::executor::block_on(r.runs(&repo(), &commit(), &CiScope::AnyEvent))
}

#[test]
fn a_push_run_with_its_jobs_is_read_as_facts_and_counted() {
    let fake = Fake::default()
        .with(
            RUNS,
            ok(&list(
                &[run_json(7, "push", "FreeSynergy-Net/rows", SHA)],
                1,
            )),
        )
        .with(&jobs_path(7), ok(JOBS));
    let Answer::Facts { value, cost, .. } = runs(&reader(&fake, 0)) else {
        panic!("facts")
    };
    assert_eq!(cost.0, 2);
    let run = &value[0];
    assert_eq!((run.id, run.attempt, &run.event), (7, 2, &CiEvent::Push));
    assert_eq!(run.workflow.file.as_bytes(), b".github/workflows/check.yml");
    assert_eq!(run.state, CiState::Completed(Outcome::Success));
    assert_eq!(run.jobs.len(), 2);
    assert_eq!(run.jobs[1].state, CiState::Running);
}

#[test]
fn a_forks_run_of_the_same_commit_names_its_own_repository_and_an_unknown_event_is_never_push() {
    let fake = Fake::default()
        .with(
            RUNS,
            ok(&list(
                &[
                    run_json(1, "pull_request", "someone/rows", SHA),
                    run_json(2, "merge_group", "FreeSynergy-Net/rows", SHA),
                    run_json(3, "push", "FreeSynergy-Net/rows", &"f".repeat(40)),
                ],
                3,
            )),
        )
        .with(&jobs_path(1), ok(JOBS))
        .with(&jobs_path(2), ok(JOBS))
        .with(&jobs_path(3), ok(JOBS));
    let Answer::Facts { value, .. } = runs(&reader(&fake, 0)) else {
        panic!("facts")
    };
    assert_eq!(
        value.len(),
        2,
        "a run of another commit is no fact of this question"
    );
    assert_eq!(value[0].event, CiEvent::ChangeRequest);
    assert_eq!(value[0].head_repository.to_string(), "someone/rows");
    assert!(matches!(value[1].event, CiEvent::Other(_)));
    assert_ne!(value[1].event, CiEvent::Push);
}

#[test]
fn a_list_the_host_cut_is_pending_never_a_shorter_list() {
    let fake = Fake::default().with(
        RUNS,
        ok(&list(
            &[run_json(7, "push", "FreeSynergy-Net/rows", SHA)],
            120,
        )),
    );
    let Answer::Pending(p) = runs(&reader(&fake, 0)) else {
        panic!("pending")
    };
    assert_eq!(p.why, PendingWhy::Incomplete);
}

#[test]
fn the_hosts_refusals_are_pending_or_refused_with_their_reason() {
    for (status, remaining, retry, wanted) in [
        (429, None, None, "rate"),
        (403, Some(0), None, "rate"),
        (403, None, Some(60), "rate"),
        (403, Some(100), None, "forbidden"),
        (404, None, None, "not-found"),
        (502, None, None, "unreachable"),
    ] {
        let fake = Fake::default().with(
            RUNS,
            Response {
                status,
                remaining,
                retry_after: retry,
                reset: Some(2_000),
                ..Response::default()
            },
        );
        let got = match runs(&reader(&fake, 0)) {
            Answer::Pending(p) if p.why == PendingWhy::RateLimited => "rate",
            Answer::Pending(p) if p.why == PendingWhy::UnreachableForNow => "unreachable",
            Answer::Refused(HostRefusal::Forbidden) => "forbidden",
            Answer::Refused(HostRefusal::NotFound) => "not-found",
            other => panic!("{status}: {other:?}"),
        };
        assert_eq!(got, wanted, "{status}");
    }
}

#[test]
fn under_the_floor_the_reader_stops_before_the_host_does() {
    let fake = Fake::default().with(
        RUNS,
        Response {
            remaining: Some(5),
            reset: Some(2_000),
            ..ok(&list(&[], 0))
        },
    );
    let r = reader(&fake, 10);
    assert!(matches!(runs(&r), Answer::Facts { .. }));
    let Answer::Pending(p) = runs(&r) else {
        panic!("pending")
    };
    assert_eq!(p.why, PendingWhy::BudgetLow);
    assert_eq!(p.until, Some(Utc::from_millis(2_000_000)));
    assert_eq!(
        fake.seen.lock().expect("lock").len(),
        1,
        "the second read made no call"
    );
}

#[test]
fn an_unchanged_answer_is_asked_with_its_etag_and_served_from_the_cache() {
    let first = Response {
        etag: Some("\"abc\"".to_owned()),
        ..ok(&list(&[], 0))
    };
    let fake = Fake::default().with(RUNS, first).with(
        RUNS,
        Response {
            status: 304,
            ..Response::default()
        },
    );
    let r = reader(&fake, 0);
    let (a, b) = (runs(&r), runs(&r));
    assert_eq!(
        (&a, &b),
        (
            &Answer::Facts {
                value: vec![],
                read_at: Utc::from_millis(1_000),
                cost: fs_module_git::Cost(1)
            },
            &Answer::Facts {
                value: vec![],
                read_at: Utc::from_millis(1_000),
                cost: fs_module_git::Cost(1)
            },
        )
    );
    let seen = fake.seen.lock().expect("lock");
    assert_eq!(
        (seen[0].1.as_deref(), seen[1].1.as_deref()),
        (None, Some("\"abc\""))
    );
}

#[test]
fn the_hosts_own_head_of_a_ref_is_a_commit_never_a_tag_object() {
    let path = "/repos/FreeSynergy-Net/rows/git/ref/heads/main";
    let fake = Fake::default().with(
        path,
        ok(&format!(
            r#"{{"object":{{"sha":"{SHA}","type":"commit"}}}}"#
        )),
    );
    let main = RefName::full("refs/heads/main").expect("ref");
    let Answer::Facts { value, .. } =
        futures::executor::block_on(reader(&fake, 0).ref_of(&repo(), &main))
    else {
        panic!("facts")
    };
    assert_eq!(value, commit());
    let tag_path = "/repos/FreeSynergy-Net/rows/git/ref/tags/v1";
    let fake = Fake::default().with(
        tag_path,
        ok(&format!(r#"{{"object":{{"sha":"{SHA}","type":"tag"}}}}"#)),
    );
    let tag = RefName::full("refs/tags/v1").expect("ref");
    assert_eq!(
        futures::executor::block_on(reader(&fake, 0).ref_of(&repo(), &tag)),
        Answer::Refused(HostRefusal::NotFound)
    );
}
