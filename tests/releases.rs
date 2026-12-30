//! The release listing against a fake host: paging to a short page, a draft, a pre-release version, a lightweight tag, a commit that is not
//! on main, an asset of another name, and the floors that fail the whole run.
//!
//! Intended mutants: a listing that stops at the first full page; a lightweight tag taken as annotated; a commit behind main kept; a failed
//! page that gives a shorter list instead of failing the run.

mod support;

use fs_git_host_github::{CollectError, ORG};
use support::*;

const TAG_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";
const COMMIT: &str = "dddddddddddddddddddddddddddddddddddddddd";

fn repo_json(name: &str, fork: bool) -> String {
    format!(r#"{{"full_name":"{ORG}/{name}","id":7,"fork":{fork},"archived":false}}"#)
}

fn release_json(tag: &str, draft: bool, assets: &[(&str, u64, u64)]) -> String {
    let assets: Vec<String> = assets
        .iter()
        .map(|(name, id, size)| format!(r#"{{"name":"{name}","id":{id},"size":{size}}}"#))
        .collect();
    format!(
        r#"{{"tag_name":"{tag}","draft":{draft},"assets":[{}]}}"#,
        assets.join(",")
    )
}

fn org_page(repos: &[String]) -> String {
    format!("[{}]", repos.join(","))
}

fn route_org(fake: Fake, repos: &[String]) -> Fake {
    let fake = fake.with(
        &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=1"),
        ok(&org_page(repos)),
    );
    // only an EMPTY page ends a list
    if repos.is_empty() {
        fake
    } else {
        fake.with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=2"),
            ok("[]"),
        )
    }
}

fn empty_page_after(fake: Fake, name: &str) -> Fake {
    fake.with(
        &format!("/repos/{ORG}/{name}/releases?per_page=100&page=2"),
        ok("[]"),
    )
}

fn annotated(fake: Fake, name: &str, tag: &str) -> Fake {
    fake.with(
        &format!("/repos/{ORG}/{name}/git/ref/tags/{tag}"),
        ok(&format!(
            r#"{{"ref":"refs/tags/{tag}","object":{{"sha":"{TAG_SHA}","type":"tag"}}}}"#
        )),
    )
    .with(
        &format!("/repos/{ORG}/{name}/git/tags/{TAG_SHA}"),
        ok(&format!(
            r#"{{"object":{{"sha":"{COMMIT}","type":"commit"}}}}"#
        )),
    )
}

fn on_main(fake: Fake, name: &str, status: &str) -> Fake {
    fake.with(
        &format!("/repos/{ORG}/{name}/compare/{COMMIT}...heads/main"),
        ok(&format!(r#"{{"status":"{status}"}}"#)),
    )
}

#[test]
fn a_good_release_is_a_candidate_with_its_assets_and_shipped_versions() {
    let fake = empty_page_after(
        route_org(Fake::default(), &[repo_json("rows", false)]),
        "rows",
    );
    let fake = fake.with(
        &format!("/repos/{ORG}/rows/releases?per_page=100&page=1"),
        ok(&format!(
            "[{}]",
            release_json(
                "v1.2.3",
                false,
                &[("rows-1.2.3.crate", 11, 500), ("rows-1.2.3.sig", 12, 10)]
            )
        )),
    );
    let fake = on_main(annotated(fake, "rows", "v1.2.3"), "rows", "ahead");
    let listing = futures::executor::block_on(reader(&fake, 0).list_releases()).expect("listing");
    assert_eq!(listing.candidates.len(), 1);
    let candidate = &listing.candidates[0];
    assert_eq!(
        (candidate.tag.as_str(), candidate.version.as_str()),
        ("v1.2.3", "1.2.3")
    );
    assert_eq!(candidate.tag_commit.as_str(), COMMIT);
    assert_eq!(candidate.assets.len(), 1);
    assert_eq!(
        (candidate.assets[0].name.as_str(), candidate.assets[0].id),
        ("rows", 11)
    );
    assert_eq!(
        listing.shipped,
        vec![("rows".to_owned(), "1.2.3".to_owned())]
    );
    assert_eq!(listing.refusals.len(), 0);
}

#[test]
fn the_named_refusals_leave_only_their_release_out() {
    let fake = route_org(
        Fake::default(),
        &[repo_json("rows", false), repo_json("forked", true)],
    );
    let releases = format!(
        "[{},{},{},{}]",
        release_json("v1.0.0", true, &[("rows-1.0.0.crate", 1, 5)]),
        release_json("v1.1.0-rc1", false, &[("rows-1.1.0-rc1.crate", 2, 5)]),
        release_json("v1.2.0", false, &[("rows-1.2.0.crate", 3, 5)]),
        release_json(
            "v1.3.0",
            false,
            &[
                ("other-1.3.0.crate", 4, 5),
                ("rows-1.3.0.crate", 5, 99_999_999)
            ]
        ),
    );
    let fake = empty_page_after(fake, "rows").with(
        &format!("/repos/{ORG}/rows/releases?per_page=100&page=1"),
        ok(&releases),
    );
    // v1.2.0: a lightweight tag; v1.3.0: annotated, behind main
    let fake = fake.with(
        &format!("/repos/{ORG}/rows/git/ref/tags/v1.2.0"),
        ok(&format!(
            r#"{{"ref":"refs/tags/v1.2.0","object":{{"sha":"{COMMIT}","type":"commit"}}}}"#
        )),
    );
    let fake = on_main(annotated(fake, "rows", "v1.3.0"), "rows", "behind");
    let listing = futures::executor::block_on(reader(&fake, 0).list_releases()).expect("listing");
    assert_eq!(listing.candidates.len(), 0);
    let why: Vec<&str> = listing.refusals.iter().map(|r| r.what.as_str()).collect();
    assert_eq!(
        why,
        vec![
            "a draft gets no row",
            "a SemVer pre-release version gets no row",
            "the tag is not annotated",
            "the tag commit is not on main",
            "a fork or an archived repo gets no row",
        ]
    );
}

#[test]
fn a_full_page_asks_for_the_next_one_and_a_failed_page_fails_the_run() {
    let full: Vec<String> = (0..100)
        .map(|n| repo_json(&format!("r{n}"), true))
        .collect();
    let fake = Fake::default()
        .with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=1"),
            ok(&org_page(&full)),
        )
        .with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=2"),
            bare(500),
        );
    let answer = futures::executor::block_on(reader(&fake, 0).list_releases());
    assert!(
        matches!(answer, Err(CollectError::CouldNotAsk(_))),
        "{answer:?}"
    );
    assert_eq!(fake.seen.lock().expect("lock").len(), 2);
}

#[test]
fn an_empty_organisation_and_an_org_without_releases_are_alarms() {
    let fake = route_org(Fake::default(), &[]);
    assert!(matches!(
        futures::executor::block_on(reader(&fake, 0).list_releases()),
        Err(CollectError::Red(_))
    ));
    let fake = route_org(Fake::default(), &[repo_json("rows", false)]).with(
        &format!("/repos/{ORG}/rows/releases?per_page=100&page=1"),
        ok("[]"),
    );
    assert!(matches!(
        futures::executor::block_on(reader(&fake, 0).list_releases()),
        Err(CollectError::Red(_))
    ));
}

#[test]
fn a_short_page_in_the_middle_does_not_end_the_list() {
    let fake = Fake::default()
        .with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=1"),
            ok(&org_page(&[repo_json("one", true)])),
        )
        .with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=2"),
            ok(&org_page(&[repo_json("two", true)])),
        )
        .with(
            &format!("/orgs/{ORG}/repos?per_page=100&type=all&page=3"),
            ok("[]"),
        );
    let listing = futures::executor::block_on(reader(&fake, 0).list_releases());
    // both repos were read (both are forks: named, no release at all is the alarm that follows)
    assert!(matches!(listing, Err(CollectError::Red(_))));
    assert_eq!(fake.seen.lock().expect("lock").len(), 3);
}
