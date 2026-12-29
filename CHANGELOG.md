# Changelog

Version = tag.

## Unreleased

- Changed (the HTTP port moved): the port of one bounded HTTPS GET (`HttpGet`, `Response` with private fields and builders, `Unreachable` with a closed reason) is the one of `fs-core-connections` 0.2.0, shared with the one HTTP implementation; this crate keeps only `Clock`. A refused lease (`UnreachableReason::LeaseRefused`) is `Refused(Forbidden)`; every other unreachable reason is `Pending(UnreachableForNow)`.
- Added (new crate, pre-V1 working version, only lightly tested, may change; AI-written, Claude Sonnet 5.5; SECURITY class): `GitHubReader` answers `HostCiRead::runs` and `ref_of` of `fs-module-git` over two ports (`HttpGet`, `Clock`). A run is read with its repository of origin (a fork's run of the same commit says so) and its workflow FILE; an event the kind does not know is `Other`, never `Push`; a run of another commit is no fact; the jobs are those of the latest attempt. `ref_of` answers only a commit (a tag object is `NotFound`). A 304 is served from the cache of the account (key: account and path); a cut list or jobs list is `Pending(Incomplete)`; 429, or 403 with a retry or no budget left, is `Pending(RateLimited)` with the host's reset time; 401 and other 403 are `Refused(Forbidden)`; 404 is `Refused(NotFound)`; the floor on the host's remaining budget is `Pending(BudgetLow)` without a call. No write word, no token, no HTTP client in this crate.
