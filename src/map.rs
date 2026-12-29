//! The answers of the host as the facts of the standard: one run of the list, one job. Pure functions over `serde_json::Value`; a field
//! that is missing or odd makes the whole answer refused (`None`), never a guess. An event the kind does not know is `Other`, never
//! `Push`; a run is listed with the repository its head commit comes from, so a fork's run of the same commit is never taken for ours.
//!
//! Pattern: Anti-corruption layer (the host's JSON to our checked values).

use fs_module_git::{
    CiEvent, CiJob, CiRun, CiState, CommitId, HostRepo, Outcome, RefName, Subject, TreePath,
    WorkflowRef,
};
use serde_json::Value;

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

fn outcome(word: &str) -> Outcome {
    match word {
        "success" => Outcome::Success,
        "failure" | "timed_out" | "startup_failure" | "action_required" => Outcome::Failure,
        "cancelled" => Outcome::Cancelled,
        "skipped" | "neutral" => Outcome::Skipped,
        other => Subject::new(other).map_or(Outcome::Failure, Outcome::Other),
    }
}

/// `status` and `conclusion` of the host as a state. A completed run without a conclusion is not a state we can name: `None`.
pub(crate) fn state(v: &Value) -> Option<CiState> {
    match text(v, "status")? {
        "queued" | "waiting" | "pending" | "requested" => Some(CiState::Queued),
        "in_progress" => Some(CiState::Running),
        "completed" => Some(CiState::Completed(outcome(text(v, "conclusion")?))),
        _ => None,
    }
}

fn event(word: &str) -> CiEvent {
    match word {
        "push" => CiEvent::Push,
        "workflow_dispatch" => CiEvent::Dispatch,
        "pull_request" | "pull_request_target" => CiEvent::ChangeRequest,
        other => Subject::new(other).map_or_else(
            |_| CiEvent::Other(Subject::new("unknown").expect("a plain word")),
            CiEvent::Other,
        ),
    }
}

fn repo_of(v: &Value) -> Option<HostRepo> {
    let (owner, name) = text(v, "full_name")?.split_once('/')?;
    HostRepo::new(owner, name).ok()
}

/// One run of `workflow_runs`. `commit` is the commit asked for: a run of another commit is not a fact of this question (`None`).
pub(crate) fn run(v: &Value, commit: &CommitId, jobs: Vec<CiJob>) -> Option<CiRun> {
    if text(v, "head_sha")? != commit.as_str() {
        return None;
    }
    // the workflow by its FILE: `path` is `.github/workflows/<file>` (a reusable workflow may add `@<ref>`)
    let file = text(v, "path")?.split('@').next()?;
    Some(CiRun {
        id: v.get("id")?.as_u64()?,
        workflow: WorkflowRef {
            file: TreePath::new(file.as_bytes()).ok()?,
            source: None,
        },
        display_name: Subject::new(text(v, "name")?).ok()?,
        event: event(text(v, "event")?),
        branch: RefName::branch(text(v, "head_branch")?).ok()?,
        head: commit.clone(),
        head_repository: repo_of(v.get("head_repository")?)?,
        attempt: u32::try_from(v.get("run_attempt")?.as_u64()?).ok()?,
        state: state(v)?,
        jobs,
    })
}

/// One job of the latest attempt.
pub(crate) fn job(v: &Value) -> Option<CiJob> {
    Some(CiJob {
        name: Subject::new(text(v, "name")?).ok()?,
        state: state(v)?,
    })
}
