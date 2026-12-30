//! The asset download over fake ports: the API names the place, a pinned port serves the bytes, one hop only; every other shape is a
//! named refusal.
//!
//! Intended mutants: a second move followed; a host that is not allowed asked anyway; a body of another length taken.

mod support;

use fs_core_connections::{HttpGet, ServiceEndpoint};
use fs_format_cargo_index::{RepoFacts, sha256_hex};
use fs_git_host_github::{AssetDownload, AssetHosts, AssetRef, HttpAssetDownload};
use support::*;

struct Pins<'a> {
    fake: &'a Fake,
    host: &'static str,
}

impl AssetHosts for Pins<'_> {
    fn pinned(&self, location: &ServiceEndpoint) -> Option<Box<dyn HttpGet + '_>> {
        (location.host() == self.host).then(|| Box::new(self.fake) as Box<dyn HttpGet + '_>)
    }
}

fn repo_facts() -> RepoFacts {
    RepoFacts {
        slug: "FreeSynergy-Net/rows".into(),
        id: 1,
        fork: false,
        archived: false,
    }
}

fn asset(size: u64) -> AssetRef {
    AssetRef {
        file: "rows-1.0.0.crate".into(),
        id: 7,
        name: "rows".into(),
        size,
    }
}

const API_PATH: &str = "/repos/FreeSynergy-Net/rows/releases/assets/7";

#[test]
fn the_bytes_come_from_the_pinned_second_port_after_one_move_and_are_hashed_here() {
    let api = Fake::default().with(API_PATH, bare(302));
    let objects = Fake::default().with("/x", ok("crate bytes"));
    let down = HttpAssetDownload::new(
        &api,
        Pins {
            fake: &objects,
            host: "objects.example.org",
        },
    );
    let got = futures::executor::block_on(down.download(&repo_facts(), &asset(11))).expect("bytes");
    assert_eq!(got.bytes, b"crate bytes");
    assert_eq!(got.sha256, sha256_hex(b"crate bytes"));
}

#[test]
fn a_host_that_is_not_allowed_a_body_of_another_length_and_a_second_move_are_refused() {
    // not allowed: the second port is never asked
    let api = Fake::default().with(API_PATH, bare(302));
    let objects = Fake::default().with("/x", ok("crate bytes"));
    let down = HttpAssetDownload::new(
        &api,
        Pins {
            fake: &objects,
            host: "elsewhere.example.org",
        },
    );
    assert!(
        futures::executor::block_on(down.download(&repo_facts(), &asset(11)))
            .expect_err("refused")
            .contains("not an allowed host")
    );
    assert_eq!(objects.seen.lock().expect("lock").len(), 0);
    // another length than the host listed
    let api = Fake::default().with(API_PATH, bare(302));
    let objects = Fake::default().with("/x", ok("crate bytes"));
    let down = HttpAssetDownload::new(
        &api,
        Pins {
            fake: &objects,
            host: "objects.example.org",
        },
    );
    assert!(
        futures::executor::block_on(down.download(&repo_facts(), &asset(99)))
            .expect_err("refused")
            .contains("not as long")
    );
    // a second move is no body
    let api = Fake::default().with(API_PATH, bare(302));
    let objects = Fake::default().with("/x", bare(302));
    let down = HttpAssetDownload::new(
        &api,
        Pins {
            fake: &objects,
            host: "objects.example.org",
        },
    );
    assert!(
        futures::executor::block_on(down.download(&repo_facts(), &asset(11)))
            .expect_err("refused")
            .contains("did not answer with them")
    );
    // the API that serves no move names no place
    let api = Fake::default().with(API_PATH, ok("{}"));
    let objects = Fake::default();
    let down = HttpAssetDownload::new(
        &api,
        Pins {
            fake: &objects,
            host: "objects.example.org",
        },
    );
    assert!(
        futures::executor::block_on(down.download(&repo_facts(), &asset(11)))
            .expect_err("refused")
            .contains("did not name a place")
    );
}
