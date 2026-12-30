//! `collect` over fake ports: what is downloaded and attested becomes a release behind the pure library's traits; a refusal leaves only
//! its asset out; the same crate and version twice keeps the first.
//!
//! Intended mutants: an unattested asset kept; a release without assets kept; the second copy of one version replacing the first.

use async_trait::async_trait;
use fs_format_cargo_index::{Attestations, CrateFiles, Releases, RepoFacts};
use fs_git_host_github::{
    AssetDownload, AssetRef, AttestationCheck, Candidate, Checked, Downloaded, Listing, collect,
};
use fs_module_git::CommitId;

struct Bytes;

#[async_trait]
impl AssetDownload for Bytes {
    async fn download(&self, _: &RepoFacts, asset: &AssetRef) -> Result<Downloaded, String> {
        if asset.name == "missing" || asset.id == 99 {
            return Err("the body was shorter than the host said".into());
        }
        let bytes = asset.name.as_bytes().to_vec();
        Ok(Downloaded {
            sha256: match asset.name.as_str() {
                "lying" => "0".repeat(64),
                _ => fs_format_cargo_index::sha256_hex(&bytes),
            },
            bytes,
        })
    }
}

struct Attests;

impl AttestationCheck for Attests {
    fn attest(&self, _: &Candidate, asset: &AssetRef, _: &Downloaded) -> Result<Checked, String> {
        if asset.name == "unsigned" {
            return Err("no attestation".into());
        }
        Ok(Checked {
            time: 1_000 + asset.id,
            run_uri: format!("run/{}", asset.id),
            signer_commit: "e".repeat(40),
        })
    }
}

fn names_len(name: &str) -> u64 {
    if name == "short" {
        99
    } else {
        name.len() as u64
    }
}

fn candidate(slug: &str, tag: &str, version: &str, names: &[(&str, u64)]) -> Candidate {
    Candidate {
        repo: RepoFacts {
            slug: slug.into(),
            id: 1,
            fork: false,
            archived: false,
        },
        tag: tag.into(),
        version: version.into(),
        tag_commit: CommitId::new(&"d".repeat(40)).expect("id"),
        assets: names
            .iter()
            .map(|(name, id)| AssetRef {
                file: format!("{name}-{version}.crate"),
                id: *id,
                name: (*name).into(),
                size: names_len(name),
            })
            .collect(),
    }
}

#[test]
fn attested_assets_become_a_release_and_the_pure_traits_answer_from_it() {
    let listing = Listing {
        candidates: vec![candidate(
            "FreeSynergy-Net/rows",
            "v1.0.0",
            "1.0.0",
            &[
                ("rows", 7),
                ("unsigned", 8),
                ("missing", 9),
                ("lying", 10),
                ("short", 11),
            ],
        )],
        ..Listing::default()
    };
    let got = futures::executor::block_on(collect(listing, &Bytes, &Attests));
    let releases = got.all();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].assets.len(), 1);
    assert_eq!(releases[0].assets[0].name, "rows");
    assert_eq!(releases[0].attested_at, 1_007);
    assert_eq!(got.bytes("rows", "1.0.0"), Some(b"rows".to_vec()));
    assert_eq!(got.bytes("unsigned", "1.0.0"), None);
    assert_eq!(
        got.verified(&releases[0], &releases[0].assets[0]),
        Ok("e".repeat(40))
    );
    let named: Vec<&str> = got.refusals.iter().map(|r| r.what.as_str()).collect();
    assert_eq!(
        named,
        vec![
            "unsigned-1.0.0.crate: no attestation",
            "missing-1.0.0.crate: the body was shorter than the host said",
            "lying-1.0.0.crate: the digest of the port is not the digest of the bytes",
            "short-1.0.0.crate: the bytes are not as long as the host listed",
        ]
    );
}

#[test]
fn a_release_with_no_attested_asset_is_no_release_and_a_version_twice_is_refused_for_both() {
    let listing = Listing {
        candidates: vec![
            candidate("FreeSynergy-Net/a", "v1.0.0", "1.0.0", &[("unsigned", 1)]),
            candidate("FreeSynergy-Net/b", "v1.0.0", "1.0.0", &[("same", 2)]),
            candidate("FreeSynergy-Net/c", "v1.0.0", "1.0.0", &[("same", 3)]),
        ],
        ..Listing::default()
    };
    let got = futures::executor::block_on(collect(listing, &Bytes, &Attests));
    let slugs: Vec<String> = got.all().iter().map(|r| r.repo.slug.clone()).collect();
    assert_eq!(slugs, Vec::<String>::new());
    assert_eq!(got.bytes("same", "1.0.0"), None);
    let twice: Vec<&str> = got
        .refusals
        .iter()
        .filter(|r| r.what.contains("came twice"))
        .map(|r| r.repo.as_str())
        .collect();
    assert_eq!(twice, vec!["FreeSynergy-Net/b", "FreeSynergy-Net/c"]);
}

#[test]
fn a_twin_whose_other_copy_failed_its_download_is_refused_too() {
    let listing = Listing {
        candidates: vec![
            candidate("FreeSynergy-Net/b", "v1.0.0", "1.0.0", &[("dup", 10)]),
            candidate("FreeSynergy-Net/c", "v1.0.0", "1.0.0", &[("dup", 99)]),
        ],
        ..Listing::default()
    };
    let got = futures::executor::block_on(collect(listing, &Bytes, &Attests));
    assert_eq!(
        got.all().len(),
        0,
        "the copy that passed is not taken alone"
    );
    assert_eq!(got.bytes("dup", "1.0.0"), None);
}
