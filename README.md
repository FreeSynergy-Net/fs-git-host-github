# fs-git-host-github

The GitHub kind of the git host standard (`fs-module-git`): answers `HostCiRead` (the CI runs of a commit by their workflow file, with their
jobs, and the host's own head of a ref) as facts. It reads only (no dispatch, no re-run, no push). It owns no HTTP client, no token and no
clock: both are ports the composition fills. Every call is counted, an unchanged answer is asked with its `ETag`, the budget the host reports
is kept and a floor stops the reads before the host does, and a list the host cut is `Pending`, never a shorter list.
Part of FreeSynergy; AI participation is named in the changelog. Licence: MIT OR Apache-2.0.
