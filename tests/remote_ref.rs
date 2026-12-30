//! `GitHubReader` as a `git.remote` kind: it passes the conformance rows of the kit against a fake host, and an answer that lists refs of
//! a prefix, a vanished repository and a refused ref are never read as a free name.
//!
//! Intended mutants: a missing tag read as free when the repository itself is gone; the first item of a list taken as the ref; a tag of a
//! tag read as a commit.

mod support;

use fs_module_git::kit::{RemoteFixture, run_remote_read_conformance};
use fs_module_git::{Answer, CommitId, HostRefusal, PendingWhy, RefName, RemoteRead, RemoteRef};
use support::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const D: &str = "dddddddddddddddddddddddddddddddddddddddd";
const E: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

const BASE: &str = "/repos/FreeSynergy-Net/rows";

fn id(text: &str) -> CommitId {
    CommitId::new(text).expect("id")
}

fn name(text: &str) -> RefName {
    RefName::full(text).expect("ref")
}

fn object(full: &str, sha: &str, kind: &str) -> String {
    format!(r#"{{"ref":"{full}","object":{{"sha":"{sha}","type":"{kind}"}}}}"#)
}

/// The answer of `git/tags/<sha>`: the object the tag names, with no `ref` field.
fn tag_object(sha: &str, kind: &str) -> String {
    format!(r#"{{"object":{{"sha":"{sha}","type":"{kind}"}}}}"#)
}

fn host() -> Fake {
    Fake::default()
        .with(
            &format!("{BASE}/git/ref/heads/main"),
            ok(&object("refs/heads/main", A, "commit")),
        )
        .with(
            &format!("{BASE}/git/ref/tags/light"),
            ok(&object("refs/tags/light", B, "commit")),
        )
        .with(
            &format!("{BASE}/git/ref/tags/v1"),
            ok(&object("refs/tags/v1", C, "tag")),
        )
        .with(
            &format!("{BASE}/git/tags/{C}"),
            ok(&tag_object(D, "commit")),
        )
        .with(
            &format!("{BASE}/git/ref/tags/nested"),
            ok(&object("refs/tags/nested", E, "tag")),
        )
        .with(&format!("{BASE}/git/tags/{E}"), ok(&tag_object(D, "tag")))
        .with(&format!("{BASE}/git/ref/tags/none"), bare(404))
        .with(BASE, ok("{}"))
        .with(&format!("{BASE}/git/ref/tags/v"), bare(404))
        .with(BASE, ok("{}"))
}

#[test]
fn the_github_kind_passes_the_kit() {
    let fixture = RemoteFixture {
        repo: repo(),
        branch: (name("refs/heads/main"), id(A)),
        lightweight: (name("refs/tags/light"), id(B)),
        annotated: (name("refs/tags/v1"), id(C), id(D)),
        nested: name("refs/tags/nested"),
        missing: name("refs/tags/none"),
        prefix_of_existing: name("refs/tags/v"),
    };
    let fake = host();
    assert_eq!(
        futures::executor::block_on(run_remote_read_conformance(&reader(&fake, 0), &fixture)),
        Ok(())
    );
}

#[test]
fn a_missing_tag_of_a_vanished_repository_is_not_free() {
    let fake = Fake::default()
        .with(&format!("{BASE}/git/ref/tags/v1"), bare(404))
        .with(BASE, bare(404));
    assert_eq!(
        futures::executor::block_on(reader(&fake, 0).remote_ref(&repo(), &name("refs/tags/v1"))),
        Answer::Refused(HostRefusal::NotFound)
    );
}

#[test]
fn a_list_of_refs_is_never_taken_as_the_ref() {
    let list = format!("[{}]", object("refs/tags/v1", C, "commit"));
    let fake = Fake::default().with(&format!("{BASE}/git/ref/tags/v"), ok(&list));
    let Answer::Pending(p) =
        futures::executor::block_on(reader(&fake, 0).remote_ref(&repo(), &name("refs/tags/v")))
    else {
        panic!("a list is no answer")
    };
    assert_eq!(p.why, PendingWhy::UnreachableForNow);
    // an object that names ANOTHER ref (a prefix match) is no match either
    let other = Fake::default().with(
        &format!("{BASE}/git/ref/tags/v"),
        ok(&object("refs/tags/v1", C, "commit")),
    );
    assert!(matches!(
        futures::executor::block_on(reader(&other, 0).remote_ref(&repo(), &name("refs/tags/v"))),
        Answer::Pending(_)
    ));
}

#[test]
fn a_ref_outside_heads_and_tags_is_refused_without_a_call() {
    let fake = Fake::default();
    assert!(matches!(
        futures::executor::block_on(
            reader(&fake, 0).remote_ref(&repo(), &name("refs/remotes/origin/main"))
        ),
        Answer::Refused(_)
    ));
    assert!(fake.seen.lock().expect("lock").is_empty());
}

#[test]
fn an_existing_annotated_tag_is_told_with_its_object_and_commit() {
    let fake = host();
    let Answer::Facts { value, cost, .. } =
        futures::executor::block_on(reader(&fake, 0).remote_ref(&repo(), &name("refs/tags/v1")))
    else {
        panic!("facts")
    };
    assert_eq!(
        value,
        Some(RemoteRef::AnnotatedTag {
            tag: id(C),
            commit: id(D)
        })
    );
    assert_eq!(cost.0, 2);
}
