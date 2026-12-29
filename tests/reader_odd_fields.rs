//! A run with an odd field is never dropped from the list, and a run of another commit costs no jobs call.
//!
//! Intended mutant: `continue` on any run that cannot be read (a red run with a null conclusion vanishes).

mod support;

use fs_module_git::{Answer, PendingWhy};
use support::*;

#[test]
fn a_run_with_an_odd_field_makes_the_whole_answer_pending_and_never_vanishes() {
    let red_without_conclusion = run_json(8, "push", "FreeSynergy-Net/rows", SHA)
        .replace(r#""conclusion":"success""#, r#""conclusion":null"#);
    let fake = Fake::default()
        .with(
            RUNS,
            ok(&list(
                &[
                    run_json(7, "push", "FreeSynergy-Net/rows", SHA),
                    red_without_conclusion,
                ],
                2,
            )),
        )
        .with(&jobs_path(7), ok(JOBS))
        .with(&jobs_path(8), ok(JOBS));
    let Answer::Pending(p) = runs(&reader(&fake, 0)) else {
        panic!("pending")
    };
    assert_eq!(p.why, PendingWhy::UnreachableForNow);
}

#[test]
fn a_run_of_another_commit_costs_no_jobs_call() {
    let fake = Fake::default().with(
        RUNS,
        ok(&list(
            &[run_json(3, "push", "FreeSynergy-Net/rows", &"f".repeat(40))],
            1,
        )),
    );
    let Answer::Facts { value, cost, .. } = runs(&reader(&fake, 0)) else {
        panic!("facts")
    };
    assert!(value.is_empty());
    assert_eq!(cost.0, 1);
}
