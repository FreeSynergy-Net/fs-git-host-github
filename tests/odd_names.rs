//! A ref or branch with odd characters never changes the request: `#`, `&`, `%`, `+` are percent-encoded in the path and the query.
//!
//! Intended mutant: a branch put into the query as it is (`a&head_sha=x` adds a second parameter).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use fs_core_connections::{GetOptions, HttpGet, Sink, Streamed, Unreachable, UnreachableReason};
use fs_core_time::Utc;
use fs_git_host_github::{Clock, GitHubReader};
use fs_module_git::{Answer, CiScope, CommitId, HostCiRead, HostRepo, RefName};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

struct Only(Mutex<HashMap<String, Vec<u8>>>);

#[async_trait]
impl HttpGet for &Only {
    async fn get_into(
        &self,
        path: &str,
        _: GetOptions,
        _: Option<&str>,
        sink: &mut Sink<'_>,
    ) -> Result<Streamed, Unreachable> {
        let body = self
            .0
            .lock()
            .expect("lock")
            .remove(path)
            .ok_or(Unreachable::new(UnreachableReason::Network))?;
        sink(&body).map_err(|_| Unreachable::new(UnreachableReason::Stopped))?;
        Streamed::body(200, body.len() as u64)
    }
}

struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> Utc {
        Utc::from_millis(1_000)
    }
}

fn only(path: &str, body: String) -> Only {
    Only(Mutex::new(HashMap::from([(
        path.to_owned(),
        body.into_bytes(),
    )])))
}

fn repo() -> HostRepo {
    HostRepo::new("FreeSynergy-Net", "rows").expect("repo")
}

const RUNS: &str = "/repos/FreeSynergy-Net/rows/actions/runs?head_sha=0123456789abcdef0123456789abcdef01234567&per_page=100";

#[test]
fn a_ref_with_odd_characters_never_changes_the_path() {
    for (name, encoded) in [
        ("a#b&head_sha=x", "a%23b%26head_sha%3Dx"),
        ("a&per_page=1", "a%26per_page%3D1"),
        ("a%2Fb", "a%252Fb"),
        ("c+d", "c%2Bd"),
    ] {
        let reference = RefName::full(&format!("refs/heads/{name}")).expect("ref");
        let fake = only(
            &format!("/repos/FreeSynergy-Net/rows/git/ref/heads/{encoded}"),
            format!(r#"{{"object":{{"sha":"{SHA}","type":"commit"}}}}"#),
        );
        let reader = GitHubReader::new(&fake, Fixed, "account", 0);
        let answer = futures::executor::block_on(reader.ref_of(&repo(), &reference));
        assert!(matches!(answer, Answer::Facts { .. }), "{name}: {answer:?}");
    }
}

#[test]
fn a_branch_with_odd_characters_is_one_query_value() {
    for (name, encoded) in [
        ("a&per_page=1", "a%26per_page%3D1"),
        ("c+d%e", "c%2Bd%25e"),
        ("x#y", "x%23y"),
    ] {
        let branch = RefName::branch(name).expect("ref");
        let fake = only(
            &format!("{RUNS}&branch={encoded}"),
            r#"{"total_count":0,"workflow_runs":[]}"#.to_owned(),
        );
        let reader = GitHubReader::new(&fake, Fixed, "account", 0);
        let commit = CommitId::new(SHA).expect("id");
        let answer =
            futures::executor::block_on(reader.runs(&repo(), &commit, &CiScope::OnBranch(branch)));
        assert!(matches!(answer, Answer::Facts { .. }), "{name}: {answer:?}");
    }
}
