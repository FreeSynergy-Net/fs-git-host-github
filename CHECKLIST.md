# Open work: fs-git-host-github

- [ ] 29.12. FIRST HEAD, NOT RELEASABLE: the HTTP implementation behind the `HttpGet` port does not exist yet (the repository `fs-connection-http` is empty): https only, host `api.github.com`, bounded body (1 MiB), the token from a vault lease per call and never in a log, no redirect to another host, the headers `ETag`, `x-ratelimit-remaining`, `x-ratelimit-reset`, `retry-after` read into `Response`. Rows for it live there.
- [ ] 29.12. The rules of the release path over these facts (a run counts only when its head commit, its repository of origin, the event `push`, the workflow file at that commit, every required job and the newest attempt all agree) are the rules of `fs-lib-release-steps`, not of this kind; rows with a fork run, a failed attempt followed by a successful one and a re-run that went red belong there and use these facts.
- [ ] 29.12. A run of a reusable workflow names the repository and commit of its file (`WorkflowRef::source`): read from the run's `referenced_workflows` once a row with a real answer exists.
- [ ] 29.12. Run times: the kind has no timeout of its own (the port's implementation owns it); a row with a port that never answers is the port's.
- [ ] 29.12. The first release: tag after the content and security rows; the `security-list.toml` entry is needed; `.fs/ci-patch.toml` leaves with the registry version of `fs-module-git` 0.2.0.
- [ ] 30.12. The CI-only head needs `.fs/ci-patch.toml` to name `fs-core-connections` (branch `c3-http-get`, 5e0d1b5a, once pushed) beside `fs-module-git`, and the lock made with both.
