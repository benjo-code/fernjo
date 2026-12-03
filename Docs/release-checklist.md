# Release checklist

This file has three parts: the reusable checklist for every release (next), the readiness result for v0.1.0, and the v0.1.0 security review with its evidence (plus one result section per later release). A release happens only on the owner's explicit instruction (`CLAUDE.md`, "Releases" and "Collaboration"); this file prepares the decision and never performs it.

## Reusable checklist (every release)

Run it on the exact commit the release will be cut from and write the result into a new "vX.Y.Z result" section.

1. **Version and metadata.** `Cargo.toml` `[workspace.package] version`, `package.json` `version` and the new `CHANGELOG.md` heading all name the release. `bash tools/check-release-version.sh vX.Y.Z` passes (it also checks the hub image tag pinned in `crates/fernjo-hub/deploy/compose.yaml` and `fernjo-hub.container`; before the release branch it fails only because Cargo.toml and package.json still say the old version). `cargo metadata --locked` and `pnpm install --frozen-lockfile` succeed (lock files current). `LICENSE-MIT`, `LICENSE-APACHE` exist; the release workflow generates `THIRD-PARTY-NOTICES.md` into `src-tauri/resources/` and every installer of the dry run contains it.
2. **Documentation matches the app.** Every claim in `README.md` (features, SSH sign-in order, shortcut table against `ui/src/lib/shortcuts.ts`, install section, privacy statement), `SECURITY.md` and the issue templates is true for this version; `[Unreleased]` names the milestones it contains. `dotnet run tools/roadmap.cs -- check` is valid.
3. **Build and test evidence on that commit.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `pnpm test`, `pnpm lint`, `cargo deny check`, `bash tools/check-workflows.sh`. The SSH integration tests count only with the throwaway container (`eval "$(tools/ssh-test-server.sh start)"`, run, `tools/ssh-test-server.sh stop`) or through the CI `rust` job, which starts it and fails when it is missing. `gh pr checks <pr>` is fully green, including the CodeQL result check and the `release.yml` dry run (five installers, smoke tests, `SHA256SUMS`).
4. **Security review.** Repeat the section "v0.1.0 security review" for what changed since the last release (secrets, webview and IPC surface, release-binary hygiene, network behaviour, data at rest, SSH algorithms, supply chain, pipeline); `gh api repos/benjo-code/fernjo/code-scanning/alerts?state=open` is empty, `/security-review` of the diff is run, gitleaks over the history is clean.
5. **Known gaps table.** List every open manual check, every unfixed finding and every unverified claim with a disposition (blocker, accepted for this release, after release). An unverified claim is never shown as verified.
6. **Attach-step rehearsal: retired (2026-11-25).** Since the `v*` tag ruleset a pushed `v0.0.0` cannot be deleted again, and `release.yml` now publishes the draft it attaches to (immutable releases, `Docs/DECISIONS.md` "M11: immutable releases, draft then publish"), so the rehearsal below would leave a public, permanent `v0.0.0` release. The `publish` job's first run in the draft form is the release itself; every step before "Publish the release" leaves only a draft, which is retried with "Re-run failed jobs" (`gh run rerun <run id> --failed`, reuses the built installers for 7 days), with `gh workflow run release.yml --ref vX.Y.Z` (builds again), or deleted. The old text, kept for the record: `workflow_dispatch` with `tag` attaches to an *existing* release, and the workflow checks out that tag and runs `tools/check-release-version.sh` on it, so the tag must exist and must equal the version in the files. A draft release does not create its tag until it is published, and the version check accepts only `[v]MAJOR.MINOR.PATCH` (no `-rehearsal` suffix, no `-rc.1`). While the files still say `0.0.0` the only tag that passes is `v0.0.0`: `git tag v0.0.0 origin/dev && git push origin v0.0.0`, then `gh release create v0.0.0 --draft --verify-tag --title rehearsal --notes rehearsal`, then `gh workflow run release.yml --ref dev -f tag=v0.0.0`; check that the draft holds the five installers and `SHA256SUMS`, then delete the draft and the remote tag (`gh release delete v0.0.0 --cleanup-tag --yes`) and the local one (`git tag -d v0.0.0`). Needs the workflow on `dev` (the default branch) and the owner's go-ahead; run it before the version files are bumped. The pushed tag `v0.0.0` (and the draft's name) is publicly visible on this public repo until the cleanup step has run, so do the cleanup right after checking the assets. Run for v0.1.0's predecessor state on 2026-11-18 (see "Step 5"): the dispatch run checked out the tag, `publish` ran, `gh release upload "$TAG"` found the draft by tag (the REST endpoint `releases/tags/{tag}` returns published releases only, so `gh` does fall back to listing), and the cleanup left no tag and no release behind.
7. **Verdict.** One go / no-go line per area (security review, installers, docs, performance, repo settings) and an overall line, or the list of blockers.
8. **Release binaries carry no build paths.** The dry run's step "Check the binary for build paths" (`tools/check-no-build-paths.sh`) is green in all four app jobs of the release commit's pull request; record the run URL.
9. **Release (only on the owner's instruction, `CLAUDE.md` "Releases").** Branch `release/vX.Y.Z` from `dev`, bump the versions in `Cargo.toml` (a build then refreshes `Cargo.lock`; commit it), `package.json` and the hub image tag in `crates/fernjo-hub/deploy/compose.yaml` and `fernjo-hub.container`, turn `[Unreleased]` into `[X.Y.Z] - YYYY-MM-DD` and add an empty `[Unreleased]`; PR to `main` (merge commit); push the tag `vX.Y.Z` on `origin/main` (the push runs `release.yml`) and right after it create the draft with `gh release create vX.Y.Z --draft --verify-tag --title "vX.Y.Z" --notes "<CHANGELOG section>"` (exact commands in `CLAUDE.md` "Releases"); `release.yml` builds, smoke-tests, attests and attaches the installers and `SHA256SUMS` to the draft and publishes it (never publish the draft by hand: an immutable published release takes no files); check the published files and `gh attestation verify` on one installer; check the hub image once the run is green: `docker buildx imagetools inspect ghcr.io/benjo-code/fernjo-hub:X.Y.Z` lists `linux/amd64` and `linux/arm64`, the tags `X.Y` and `latest` show the same digest, and `gh attestation verify oci://ghcr.io/benjo-code/fernjo-hub:X.Y.Z --repo benjo-code/fernjo --signer-workflow benjo-code/fernjo/.github/workflows/release.yml --source-ref refs/tags/vX.Y.Z` passes; merge `main` back into `dev` (merge commit).

## v0.1.0 result

Date: 2026-11-18. Branch `feature/m06-packaging-release-readiness`, PR #10 to `dev`, **merged into `dev` on 2026-11-18 as the squash commit `d0b6a5a`** (read with `gh pr view 10`: state MERGED). Commit hashes named in this file (`8c986c4`, `e47866c`, `6bf5edb`, `408d66b` and the fix commits) are commits of the PR branch; after the squash they exist only in the PR's history, not on `dev`. The evidence in Steps 1-3 below was recorded at the head `8c986c4` of that time; the code that will ship is newer (21 security-fix commits, code head `e47866c`), and its evidence is in the subsection "Update: M6 security fixes" of Step 3. The `8c986c4` evidence supersedes the earlier runs at `5265b2f` and `36291de`: after `5265b2f` the final review fix wave also changed code (`crates/fernjo-core/src/tree.rs`, `crates/fernjo-vault/src/vault.rs` and `entry_tests.rs`, `ui/src/lib/theme.svelte.ts` and its test), `src-tauri/tauri.conf.json` (copyright string) and a comment in `.github/workflows/ci.yml`, besides documentation and `tools/perf/cdp.mjs`. Real-app checks that were run on a built binary (security review Steps 1-4, the CSP check of M6) predate that wave; the sentinel check, the navigation guard, the new unlock/rollback and synced-host flows and the performance run were repeated on a binary built from `6bf5edb` and are recorded in the subsection "Update: real-app checks on `6bf5edb`" of Step 3. The CSP check was not repeated.

### Step 1: Version and metadata

- `Cargo.toml` `[workspace.package]` version `0.0.0`, `package.json` version `0.0.0`. `bash tools/check-release-version.sh v0.1.0` exits 1 with `error: Cargo.toml [workspace.package] version '0.0.0' does not match tag version '0.1.0'` and the same for `package.json`: the **expected state** today; the release procedure (step 8 above) bumps both and the CHANGELOG heading. No file has been bumped on this branch on purpose.
- `cargo metadata --locked`: ok. `pnpm install --frozen-lockfile`: "Lockfile is up to date".
- `LICENSE-APACHE` and `LICENSE-MIT` exist. `src-tauri/resources/THIRD-PARTY-NOTICES.md` in the repo is a placeholder on purpose (guarded by `tauri_conf.rs`, `notices_are_a_bundle_resource`); the release workflow generates the real file. In the dry-run installers of run `44205574554` the notices were found in all five installers (security review, Step 3); the dry run of the final head `8c986c4` built and smoke-tested the Windows, Linux, macOS arm64 and macOS x64 installers again with the changed `tauri.conf.json` (run `44225065951`, jobs success, `publish` skipped by design; I did not re-inspect the installers' contents for the notices after `44205574554`). A local `pnpm tauri build --no-bundle` was not repeated here, so a local build ships the placeholder.

### Step 2: Documentation

- README checked against the code: SSH sign-in order (agent, key, stored password, keyboard-interactive, typed password, `crates/fernjo-ssh/src/auth_plan.rs`), shortcut table (matches `ui/src/lib/shortcuts.ts`: Ctrl+Shift+letter, Cmd+letter on macOS, Ctrl+Tab), "Pageant is not supported yet" (no Pageant code in `fernjo-ssh`), backup format link (`Docs/backup-format.md` exists). The README states no import limits, so none to check. Corrections made here: the macOS checksum command (`shasum -a 256 -c --ignore-missing` is not supported by every stock `shasum`, now `shasum -a 256 <file>` and compare), a privacy statement in the Security section, the threat model note in `SECURITY.md`, and `[Unreleased]` now covers M0 to M6 with the M6 security changes. The FUSE note stays marked as from documented behaviour; the macOS install text (Intel Mac; the Apple Silicon dmg not started on a real Apple Silicon Mac) and the Linux AppImage start (under Wayland) were updated afterwards to the owner's reports and answers of 2026-11-18 (steps not itemised).
- Issue templates (`bug.md`, `feature.md`, `idee.md`) exist; `SECURITY.md` names private vulnerability reporting, which is enabled (security review, Step 8).
- `dotnet run tools/roadmap.cs -- check`: "Roadmap is valid and ROADMAP.md is up to date." (run after these edits).

### Step 3: Build and test evidence

Local gate on Windows (2026-11-18, on `8c986c4`, after the fix wave; `cargo deny check` was not re-run locally for the fix wave, which changed no dependency, and counts through the CI job `cargo-deny` below):

| Command | Result |
|---|---|
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo test --workspace --locked` | 541 passed, 0 failed, 2 ignored (summed over all test binaries; the live-SSH tests skipped, no container: see CI) |
| `pnpm test` | 36 files, 443 tests passed |
| `pnpm lint` | ESLint, Prettier and svelte-check: 0 errors, 0 warnings |
| `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok (run on `5265b2f`; dependencies unchanged since, CI job `cargo-deny` on `8c986c4` passed) |
| `bash tools/check-workflows.sh` | exit 0 |
| `dotnet run tools/roadmap.cs -- check` | valid, `ROADMAP.md` up to date |

Not run locally: the SSH integration tests (the Docker daemon is not running here and was not started). They count through CI: the `rust` job of run `44225065911` at `8c986c4` (https://github.com/benjo-code/fernjo/actions/runs/44225065911) started the OpenSSH container (`FERNJO_TEST_SSH_ADDR` set; without it the tests fail under `CI`), ran `cargo test --workspace` on Linux and passed: summed over the log's test binaries 544 passed, 0 failed, 2 ignored. The `fernjo-ssh` binaries report `lib` 32, `agent` 1, `auth` 7, `connect` 13, `timeout` 2 passed. The log shows the Unix-mode tests (`data_files_are_owner_only_and_a_new_folder_is_private`, `known_hosts_is_owner_only_and_a_new_folder_is_private`, `vault_files_are_owner_only_and_a_new_folder_is_private`), `client_config_offers_exactly_the_reviewed_algorithms` / `client_config_offers_no_weak_algorithms` and the fix wave's own tests (`a_save_that_would_exceed_the_load_cap_is_refused_and_writes_nothing`, `reordering_inside_an_already_too_deep_folder_is_allowed`) passing. This closes the OPEN items "SSH integration tests after the russh update and the host key change" and "Unix file-mode tests" of the security review for Linux (not macOS). I did not read each integration test's output line by line.

CI of PR #10 at the final head `8c986c4` (`gh pr checks 10` and `gh run view`, read after the runs finished; the runs at `5265b2f` (`44218999770`, `44218999630`, `44218999595`, `44218999613`) and `36291de` are superseded):

| Check | Result | Run |
|---|---|---|
| `rust`, `ui`, `tauri-build`, `cargo-deny`, `workflows` (workflow CI) | pass | `44225065911` |
| `roadmap` | pass | `44225066092` |
| `build (windows)`, `build (linux)`, `build (macos-arm64)`, `build (macos-x64)` (release.yml dry run with installer smoke tests, `publish` skipped as designed) | pass | `44225065951` |
| `analyze (rust)`, `analyze (javascript-typescript)` | pass | `44225065928` |
| **`CodeQL` (code scanning result check on the PR)** | **FAIL when first read, now pass** (see below): "4 new alerts including 4 critical", all `rust/hard-coded-cryptographic-value`, in test code: `crates/fernjo-import/tests/map.rs` lines 775 and 795 and `crates/fernjo-vault/src/vault.rs` (lines 756 and 765 on `8c986c4`; 740 and 749 before the fix wave moved them) (test passwords such as `"secret-for-the-test"`, `"another long password"`); the same alerts 106 to 109 on `refs/pull/10/merge`; the fix wave introduced no new alert. Resolved 2026-11-18: the four alerts were dismissed (reason "used in tests") by the controller on the owner's explicit instruction, and the check run https://github.com/benjo-code/fernjo/runs/134540229448 is `success` ("No new alerts in code changed by this pull request"); `gh api repos/benjo-code/fernjo/code-scanning/alerts?state=open --jq length` returns 0 | first read: https://github.com/benjo-code/fernjo/runs/134536498812 |

The 98 earlier alerts of this rule were dismissed by the owner as "used in tests" (security review, Step 7). These four (106-109) are the same class (hard-coded test values in new tests); they were new and open when first read and the check was red. **Resolved 2026-11-18:** the owner explicitly authorised dismissing them and the controller did so (not the agent that wrote this report), reason "used in tests", with a comment; all four read back as `dismissed` / `used in tests`, no alert is open (`gh api repos/benjo-code/fernjo/code-scanning/alerts?state=open --jq length` returns 0, also on `ref=refs/pull/10/merge`), and the PR check `CodeQL` is `pass`. Total dismissed: 107 (103 on the default listing plus 106-109). The `CodeQL` check is not a required check of `dev` or `main`.

#### Update: M6 security fixes (code head `e47866c`)

After the review the owner decided (2026-11-18) to fix the three Medium findings (14, 15, 16) and the navigation guard (4) before v0.1.0; plan `Docs/superpowers/plans/2026-11-18-milestone-06-security-fixes.md`, 21 commits `0788c9d..e47866c`, each reviewed, plus a final whole-diff review. CI at `e47866c` (read with `gh run view`): workflow `CI` run `44297964037` (jobs `rust` with the OpenSSH container: `fernjo-ssh` agent 1, auth 7, connect 15, timeout 2, and the Linux Unix-mode tests; `ui`, `tauri-build`, `cargo-deny`, `workflows`) success; `Release` dry run `44297965562` (four platform builds, installers smoke-tested, `publish` skipped by design) success; `Roadmap` run `44297963774` success; `CodeQL` run `44297963639` success, 0 open code-scanning alerts. The commits after `e47866c` on this branch change only documentation, `README.md`, `CLAUDE.md`, the roadmap files and one UI component (`VaultNote.svelte`: no lock note line for `keychain_unavailable`, with its test); `git diff --stat e47866c..HEAD` shows exactly that, so the CI runs above cover all Rust code, and the UI component change is covered by the local gate recorded in the report of this task (`pnpm test` 37 files, 465 tests; not by a CI run until the branch is pushed). CI of the newest head `aca8765`: `CI` run `44301729392` and `Roadmap` run `44301729527` success; the `Release` dry run `44301729416` and `CodeQL` run `44301729479` were in progress when this was recorded. Real-app checks of the new flows were not run at that time; they were run afterwards, see the next subsection.

#### Update: real-app checks on `6bf5edb`

Date 2026-11-18, Windows 11. Binary: `pnpm tauri build --no-bundle` (exit 0) from the head `6bf5edb`; the only uncommitted file was `.gitleaks.toml`, which is not code and not built in. Every app run used a scratch `FERNJO_DATA_DIR` (device folder `<dir>/.device`), the DevTools port (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`) and CDP input only (`Input.dispatchMouseEvent`, `Input.insertText`, `Input.dispatchKeyEvent`, `Runtime.evaluate`, `Page.captureScreenshot`); windows were closed with `CloseMainWindow` (graceful). "Unlock automatically on this device" was never ticked (no Credential Manager item), `%APPDATA%\fernjo` and `%LOCALAPPDATA%\fernjo-device` were not read or touched, the SSH server was the throwaway container of `tools/ssh-test-server.sh` (127.0.0.1 only, removed afterwards; `docker ps -a` shows no fernjo test container). Screenshots (read and judged) are in the agent scratchpad, not in the repo. Afterwards no `fernjo.exe` was running and ports 1420, 8099 and 9222 were free.

| Check | Command / method | Result |
|---|---|---|
| gitleaks (gap 9) | `MSYS_NO_PATHCONV=1 docker run --rm -v "C:/VS-Code/fernjo:/repo:ro" ghcr.io/gitleaks/gitleaks:v8.30.1 detect --source /repo --redact --no-banner` with the repo's `.gitleaks.toml` (read: `extend.useDefault`, two allowlists, each limited to rule `generic-api-key` and to exact file paths; the UI one also to the regex `(STORAGE_KEY\|KEY) = "fernjo\.…"`) | 87 commits scanned, `no leaks found`, exit 0. The file was added by the controller after a first run without a config had found 24 hits (22 `generic-api-key` in the four mRemoteNG fixture files, 2 on the UI's localStorage key `fernjo.expanded.v1`); the controller's negative control (a fake AWS-style key in a non-allowlisted file) still fired. See gap 9 for the one point left for the owner |
| Sentinel secrets through a real SSH authentication (gap 10) | Vault created through the real create form with a sentinel master password; a stored password credential with a sentinel password and a sentinel user name; a connection to the container using it; the connection opened by selecting the row and pressing Enter in the tree. The host key prompt appeared and was trusted; the container log (`LogLevel VERBOSE`) shows `Invalid user <sentinel user>` and `Failed password for invalid user …` (the stored sentinel was sent), then the keyboard-interactive prompt (screenshot) got a second sentinel typed in (`Failed keyboard-interactive/pam`), and a third connection without a credential got a third sentinel typed into its password prompt. Success path: a connection with a credential holding the container's real test user and password connected (`Accepted password for fernjo`, terminal shows the shell banner). Also: vault locked and unlocked again through the real unlock form with the master password, and `reveal_credential` called. App closed gracefully. A byte search (a small Node script, files read as raw bytes, ASCII and UTF-16LE) for the four sentinels, the prefix `FJ-SENTINEL-` and the container's real password over the scratch data folder including `.device` (8 files, 3099 bytes), the WebView2 user-data folder `%LOCALAPPDATA%\io.github.benjo-code.fernjo` (790 files, 118 MB) | **0 matches** for every secret in both locations (also over the four other scratch folders and the WebView2 folder again after all runs, 789 files). The cred user name (not a secret, it lives in the vault) is also absent from `connections.json`. Positive control: a file with the sentinels in a throwaway subfolder inside the WebView2 folder (removed afterwards) and one next to the scratch folders was found (master 1, prefix 2). The app writes no log files of its own (the only `*.log` files in the WebView2 folder are WebView2's leveldb/diagnostic files, searched with the rest) |
| Unlock / rollback flow (gap 23) | Scratch vault: created, 2 entries (file copy A, generation 3 per `.device/vault-marks.json`), a third entry (file B, generation 4), app closed; A copied over `vault.fernjo`; app started; unlock through the real form with the master password | Vault shown locked; the unlock failed with "The vault file is older than the version this device last opened (generation 3, last seen 4). Another device or a sync tool may have put an older copy back." and the buttons Unlock, **Open the older vault**, Cancel (screenshot read; the buttons wrap onto two lines at the 300 px sidebar, readable). **Open the older vault** unlocked it with the 2 entries of A; `vault-marks.json` went from generation 4 to 5 (file re-stamped, sha256 changed from A's), `vault.fernjo.bak` has A's bytes (it also had them before; the `.bak` check is therefore consistent but not independent). A normal restart unlocked with the master password and **no prompt**; after adding an entry (mark 6) a restart with that newer file again showed **no prompt**. Bonus: putting file B back (older than mark 6) showed the prompt again, as designed. Marks file structure: `{"schemaVersion":1,"marks":{"<vault id>":<generation>}}` plus a `.bak` of it |
| Synced host key prompt (gap 24) | Scratch vault with the container's real credential and one connection. (1) First connect: "Trust this host key?" -> Trust and connect -> connected. (2) Reconnect: no prompt, connected (`Accepted password` 72 ms after the TCP connection). (3) Simulated "another device synced the line": `.device/known_hosts.confirmed` deleted while `known_hosts` keeps the entry; reconnect with the app still running | The prompt "Confirm this host key?" appeared with "This host key was added by another device or file. This device has not confirmed it. If you did not add this host yourself on one of your devices, cancel." and the buttons Confirm and connect / Connect once / Cancel (screenshot read). **No authentication traffic before the answer:** the container log (`/config/logs/openssh/current`) shows only the line `Connection from …` while the prompt was open for 2.5 s; `Accepted password` appears about 3 s after the connection, right after the click on Connect once. Connect once -> connected; reconnect -> prompt again (nothing recorded, `known_hosts.confirmed` still absent); Confirm and connect -> connected, `known_hosts.confirmed` recreated; reconnect -> silent. Changed key: the key field of the line in both `known_hosts` and `known_hosts.confirmed` replaced with a freshly generated ed25519 key: reconnect showed "The host key has changed" with stored and offered fingerprints and Cancel / Replace key and connect (screenshot read), not the synced prompt; again nothing but `Connection from` in the log until cancelled |
| Navigation guard on the final code (finding 4, gap 5) | Release app, a local Node server on 127.0.0.1:8099 logging every request; from the page via `Runtime.evaluate`: `location.href`, `location.assign`, `window.open(url)`, `window.open(url, '_self')`, a created anchor `.click()`, anchor with `target=_blank`, a created GET form `.submit()`, a created POST form `.submit()`; then a reload and a click on "New folder" in the real UI | After every attempt the page stayed `http://tauri.localhost/` with the tree rendered, no second DevTools target, no remote content shown. Server log: **exactly one blind GET per top-level GET navigation** (5 requests: `location.href` `/loc-href`, `location.assign` `/loc-assign`, `window.open(.., '_self')` `/win-open-self`, anchor `/anchor`, GET form `/form-get?q=x`, each `Sec-Fetch-Dest: document`, `Sec-Fetch-Mode: navigate`, `Referer: http://tauri.localhost/`); **no request** for `window.open` into a new window, the `_blank` anchor and the POST form. The residual described in finding 4 is therefore also visible with the query string of a GET form and the origin as referer. After the reload the UI worked (New folder added a row) |
| First start with an existing v1 vault (gap 26, safe variant) | The committed golden fixture `crates/fernjo-vault/tests/fixtures/v1-no-generation.fernjo` copied as `vault.fernjo` into a fresh scratch folder (password from `golden_v1.rs`); app started, unlocked through the real form | Folder held only `vault.fernjo` at start and after unlock; no age prompt; the 3 entries (Web server, Deploy key, Jump host) listed; the file's sha256 unchanged after unlock. After adding an entry: `vault.fernjo` changed, `vault.fernjo.bak` has the original's hash, the `.device` folder (with `vault-marks.json`, generation 1) appeared only then. This is not the owner's real vault; gap 26 stays an owner check for the real files |
| Performance (gap 17) | `powershell -File tools\measure-performance.ps1 -Exe target\release\fernjo.exe -Runs 10 -TreeDir <scratch dir from generate_tree 500>`, one session | Cold start median **938 ms** (max 1081; runs 1040, 1081, 1043, 995, 937, 940, 914, 930, 921, 916; target under 2000). Idle private working set **3.6 MiB** fernjo only, **66.9 MiB** with WebView2 (7 processes; target about 150 MB). Filter median **29.8 ms**, max 52.3 ms, cold first update 115.1 ms (20 updates). Earlier three sessions: 932 / 954 / 992 ms, 60.8-69.5 MiB, 29.5-32.7 ms: the numbers did not move with the security fixes |

Not covered here and still open when this subsection was written (gaps 21, 12, 16, 25 were later covered by the owner's reports and gap 15 by the rehearsal, see the updates and Step 5): gap 21 (the theme restart persistence needs the real `settings.json`, Windows cannot redirect the config folder, so it stays an owner check), gaps 12, 13, 16 (real installs and real hosts), gap 15 (attach rehearsal), and gap 25 on macOS and Linux. Not checked: the keychain path (never ticked "Unlock automatically").

#### Update: final head `408d66b`, merge and attach rehearsal

Date 2026-11-18. Final head of PR #10 before the merge: `408d66b`. Runs at that head (read again with `gh run view`; all conclusion success, `headSha` `408d66b…` for the first two): workflow `CI` run `44377141723` (jobs `rust` with the SSH container tests, `ui`, `tauri-build`, `cargo-deny`, `workflows`), `Release` dry run `44377141638` (four platform builds with the new NSIS `installerIcon`, smoke tests, `publish` skipped by design), `Roadmap` run `44377142096`, `CodeQL` analysis run `44377141388`. The PR check `CodeQL` (code-scanning result) first showed 9 new test-code alerts 110-118; dismissed as "used in tests" with the owner's authorisation, 0 open alerts, check passed (gap 1). `gh pr view 10`: MERGED, merge commit `d0b6a5a` (squash) on `dev`. The attach-step rehearsal ran afterwards on `dev` and passed (run `44378870114`, Step 5, gap 15); the tag and the draft release are gone. The version files are still `0.0.0` until the release procedure.

### Step 4: Known gaps

Proposed dispositions; the owner decides. "Blocker" means: do not release until resolved.

| # | Gap | Evidence / what is missing | Proposed disposition |
|---|-----|----------------------------|----------------------|
| 1 | CodeQL result check red on PR #10 (4 test-code alerts) | See Step 3 | **Resolved 2026-11-18**: alerts 106-109 dismissed by the controller on the owner's explicit instruction, reason "used in tests"; open alerts 0, PR check `CodeQL` pass (run `134540229448`). No longer a blocker. **Again at the final head `408d66b`:** the PR check `CodeQL` showed 9 new open alerts 110-118 (`rust/hard-coded-cryptographic-value` and `rust/cleartext-logging` in test code: `crates/fernjo-vault/src/generation_tests.rs`, `crates/fernjo-vault/tests/golden_v1.rs`, the test module of `src-tauri/src/vault_commands.rs`; made-up literals such as `wrong` and `hunter2-golden`); the owner had authorised dismissing test-code alerts of this class, the controller dismissed them as "used in tests" on 2026-11-18, `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length` returns 0 (read again for this entry) and the PR check passed |
| 2 | Vault rollback (finding 14, Medium) | **Fixed 2026-11-18** (owner decision: fix first) with a generation counter and per-device marks; limits in the finding row and `SECURITY.md` (first open on a new device, equal-generation divergence, mixed builds, device folder in a synced tree). The prompt flow was run in the real app on 2026-11-18 (gap 23, passed) | Fixed, no longer an owner decision; residual limits accepted and documented |
| 3 | Keychain item deleted on any `tampered` result (finding 15, Medium) | **Fixed 2026-11-18**: never deleted; the unlock note says why auto-unlock did not work | Fixed, no longer an owner decision |
| 4 | Synced `known_hosts` and `connections.json` not integrity-protected (finding 16, Medium) | **Reduced 2026-11-18** (owner decision: fix first): per-device confirmation of hosts, see finding row 16 for what it does not protect; `connections.json` still has no integrity protection | Fixed as far as described; residual limits documented in `SECURITY.md`; the prompt flow was run in the real app on 2026-11-18 with a simulated second device (gap 24, passed); a true two-machine run is optional |
| 5 | Navigation guard on the main webview (finding 4, Low) | **Fixed with a residual 2026-11-18**: remote origins are refused; WebView2 still sends one blind GET for a cancelled top-level GET navigation. Run on Windows on the final code 2026-11-18: page unchanged after eight navigation attempts, one blind GET per top-level GET navigation (Step 3, update). Platform origin check on macOS and Linux not run (gap 25) | Fixed, residual documented; Windows verified; macOS and Linux open (gap 25) |
| 6 | Required checks of `main` and `dev` lack `workflows` (finding 8) | Added by the controller on 2026-11-18 with the owner's authorisation (GitHub write); the read-back of the protection was not repeated in this task | Done; not a blocker |
| 7 | Dependabot: `glib` 0.18.5 (Tauri's GTK3 stack) and `minimatch` 10.2.6 (dev only) | `pnpm audit --prod` clean; glib in `Docs/DECISIONS.md` since M0 | Accepted for v0.1.0; revisit with Tauri / typescript-eslint |
| 8 | Unexplained background HTTPS connection of the Windows web view (WebView2) about 60 s after start (finding 5) | Address registered to Microsoft; purpose not verified; one mitigation tried, did not stop it; macOS and Linux not checked | Accepted, stated in the README privacy statement; investigate after release |
| 9 | gitleaks over the history | **Run 2026-11-18**: v8.30.1 over all 87 commits finds 24 hits without a config (22 `generic-api-key` in the mRemoteNG import fixtures `crates/fernjo-import/tests/fixtures/{custom-key.xml,default-key.xml,owner-confCons.xml,vectors.json}`: encrypted test passwords and key vectors; 2 on the UI's localStorage key name `fernjo.expanded.v1` in `ui/src/lib/store.svelte.ts` and `store.test.ts`). `.gitleaks.toml` (new, narrow: rule `generic-api-key`, exact paths; the UI paths also only for the `KEY = "fernjo.…"` pattern) makes it `no leaks found`, exit 0, and a negative control (a fake AWS-style key in another file) still fires. Re-run by the agent of the real-app checks with the config: clean, same result. **Fixture question, resolved by the owner on 2026-11-18 (in chat):** `owner-confCons.xml` is a test file with throwaway IPs and throwaway passwords only, no real host names, user names or passwords. Before that, the only evidence was the wording "sanitised" (header of `crates/fernjo-import/tests/owner.rs`, roadmap M5 task "Owner provides a sanitised `confCons.xml`", `Docs/DECISIONS.md`; one commit, `a8c7da8`). What the agent saw (counts only, nothing decrypted): 12 hosts, all private-range addresses (none in documentation ranges), 12 user names (7 distinct), no descriptions or domains. `DECISIONS.md` now calls it "the owner's test export" instead of "the owner's real file" | **Allowlist accepted, gitleaks no longer a blocker.** The fixture is confirmed test data by the owner's statement of 2026-11-18 (not verified independently; the fixture is not modified) |
| 10 | The sentinel secret check reaching a real SSH authentication | **Run 2026-11-18** on `6bf5edb` against the container, see Step 3, "Update: real-app checks": sentinels went through real authentication attempts (failed and successful) and through a session prompt; 0 matches in the scratch data folders (incl. `.device`) and the WebView2 user-data folder, positive control found | Done, passed |
| 11 | Unix-mode and SSH integration tests on macOS | Linux is covered by CI; macOS has no CI job running tests | Accepted for v0.1.0, with the macOS caveat in the README |
| 12 | Manual checks on Linux, macOS and Windows for M0 to M5 (roadmap "Open manual checks (owner)": themes, drag and drop, single instance, CSP, keychain round trip, shortcuts, `pgrep fernjo`, import flow) | Postponed by the owner. **macOS: reported by the owner 2026-11-18, steps not itemised:** the checks of the macOS manual list ('C' steps: DMG from a browser-downloaded ZIP with the quarantine flag, drag to Applications, Gatekeeper block and Open Anyway or `xattr`, window opens with the UI, theme Dark and restart, create a connection, drag and drop, second start focuses the first window, Cmd+K and Cmd+W, vault with "Unlock automatically" and restart with the Keychain prompt, Import & backup with `owner-confCons.xml`) 'all worked' on a macOS 15 laptop, an **Intel Mac** (owner's answer 2026-11-18), so the tested image was the x86_64 dmg (`installers-macos-x64`); the Apple Silicon dmg has not been started on a real Apple Silicon Mac (no per-step results, screenshots or logs). **Linux: reported by the owner 2026-11-18, steps not itemised:** the Linux manual list ('B' steps: AppImage start, window with UI, theme and restart, create a connection and drag and drop, second start focuses the first window, `Ctrl+Shift+K` and `Ctrl+Shift+W`, vault with "Unlock automatically" and restart, Import & backup with `owner-confCons.xml`) 'all worked' on a CachyOS (Arch) laptop without the `WEBKIT_DISABLE_DMABUF_RENDERER` variable; the session was **Wayland** (owner's answer 2026-11-18); not stated: whether `fuse2` was installed, the desktop environment; no per-step results. The owner also saw a placeholder icon in the title bar (gap 27). **Windows: reported by the owner 2026-11-18 from the owner's Windows test PC (a separate gaming PC, not the development VM), steps not itemised:** 'otherwise everything worked there' (the 'A' list: setup run, SmartScreen flow, per-user install, first start, the in-app checks including the theme restart), **except that the installer `fernjo_0.0.0_x64-setup.exe` had no fernjo icon (gap 28)**; recorded as reported, not independently verified | macOS, Linux and Windows parts: done as owner-reported. Accepted for v0.1.0 **only** with the README stating what was not verified (the `.deb` on a real desktop, other distributions, the Apple Silicon dmg on a real Apple Silicon Mac); the owner decides whether to announce all three platforms |
| 13 | The owner's real hosts for M4 (each auth method, `vim`, `htop`, ten tabs), the Windows ssh-agent pipe, and the four unused native dialogs of M5 | Open in the roadmap block | Accepted for v0.1.0 (the owner used five real connections on 2026-11-17); recommended before release: a short real-host run on Windows |
| 14 | Installers unsigned (SmartScreen, Gatekeeper warnings), macOS not notarised | Documented in the README install section | Accepted for v0.1.0 (decided by design); signing after release |
| 15 | Attach step of `release.yml` against a real release is unproven (`publish` is skipped on `pull_request`) | The dry run proves the builds, smoke tests and artifacts, not the upload to a release or `SHA256SUMS` attachment | **Closed 2026-11-18**: the rehearsal ran with the owner's authorisation, see Step 5 (run `44378870114` success, the draft held the five installers and `SHA256SUMS`, checksums verified, cleanup verified). The attach step is proven for the `0.0.0` files; the real v0.1.0 run uses the `release` event path of the same workflow |
| 16 | Installers smoke-tested on CI runners; the macOS x86_64 dmg was started on a real Intel Mac (macOS 15 laptop), reported by the owner 2026-11-18, steps not itemised; the Apple Silicon dmg only on CI runners (mounted, `lipo` architecture checked, smoke test on the hosted runner), never on a real Apple Silicon Mac; the Linux AppImage was started on a real desktop (CachyOS laptop, reported by the owner 2026-11-18, steps not itemised, under Wayland, desktop environment not stated); the Windows setup was run on the owner's Windows test PC (a separate gaming PC), reported by the owner 2026-11-18, steps not itemised, with the installer showing no icon (gap 28, fixed in code, to be re-checked on the next installer build); the `.deb` on Debian or Ubuntu never started on a real desktop | README says so for the `.deb` and the Apple Silicon dmg; the macOS (Intel) and Linux AppImage (Wayland) texts are updated | macOS Intel dmg, Linux AppImage and Windows setup: done as owner-reported. `.deb` and the Apple Silicon dmg on real hardware: open, non-blocking, accepted for v0.1.0 (the README states them) |
| 17 | Performance measured on Windows only | `Docs/performance.md`: cold start 932-992 ms median (target under 2 s), idle 61-70 MiB with web view (target about 150 MB), filter median 30-33 ms; Linux and macOS are owner runs | Accepted for v0.1.0; the figures are one machine (Ryzen 7 3800X) and the filter's cold first update was 125-159 ms. Re-measured on the final code `6bf5edb` on 2026-11-18 (Step 3, update): cold start median 938 ms, idle 3.6 / 66.9 MiB, filter median 29.8 ms, first update 115.1 ms |
| 18 | Low findings 6, 17, 18, 19 (build paths in binaries, vault and SSH Lows, import/backup Lows) | Backlog entries are made by the controller in Task 11 | After release (backlog) |
| 19 | `deny.toml` advisory ignores | `RUSTSEC-2023-0071` removed; `RUSTSEC-2024-0370`, `-2026-0370/0371/0372`, `-2026-0543` kept, each with a reason and still matching crates in the lockfile; `cargo deny check` green | Accepted |
| 20 | A stored connection whose host is now refused (`invalid_host`, for example an imported `a,b`) fails to open until the host is corrected | Task 9 wave 2 report | Accepted, in the CHANGELOG |
| 21 | Restart persistence of the theme setting never verified in the real app (Task 2): `Browser.close` over CDP did not exit the app, only a page reload showed `data-theme="dark"` | A graceful close and relaunch was not run | **Reported by the owner 2026-11-18 (Windows test PC, steps not itemised; 'otherwise everything worked', the theme restart is part of that checklist): done as reported, not independently verified.** Original owner check, kept for reference. Procedure: pick Dark in Settings, close the window normally (not a forced stop), relaunch with the DevTools port (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`) and read `document.documentElement.dataset.theme` through it before the first paint (Task 2 recipe: sample at `DOMContentLoaded`); it must be `dark`. On Windows overriding `APPDATA` does not redirect the config folder, so use the real settings (see row 22) or make this the first manual run |
| 22 | **Done by the owner 2026-11-18** (file deleted, per the controller; not re-read here). Was: a stray real `%APPDATA%\fernjo\settings.json` containing `{"schemaVersion":1,"theme":"dark"}` was created by the Task 2 real-app run (Windows ignores the `APPDATA` override); the file did not exist before, no `.bak`, the agent's delete was blocked and it was deliberately not deleted. It makes the owner's real app start in Dark | `connections.json`, `vault.fernjo`, `known_hosts` were not touched | Owner deletes the file, or sets the theme back in Settings (System is the default without the file) |
| 23 | Real-app check of the unlock/rollback prompt flow | **Run 2026-11-18** on `6bf5edb`, scratch data folder, passed: the older file is refused after the correct master password with the "older than the version this device last opened" text and "Open the older vault"; accepting it unlocks (2 entries), re-stamps (mark 4 -> 5) and keeps the pre-accept bytes as `.bak`; a normal restart and a restart with a newer file show no prompt (Step 3, update) | Done, passed. Not covered: the keychain auto-unlock path (never ticked) |
| 24 | Real first connect after sync (the synced-host prompt) | **Run 2026-11-18** on `6bf5edb` with the container; the second device was simulated by deleting `.device/known_hosts.confirmed` while `known_hosts` kept the entry: "Confirm this host key?" appears before authentication (container log: no auth line until the answer), Connect once records nothing, Confirm and connect then silent, a changed key shows the changed-key warning instead (Step 3, update) | Done, passed on one machine. A true two-machine run is optional; it would add only the sync tool itself |
| 25 | Navigation guard origins on macOS and Linux (`tauri://localhost` allowed, nothing else) never run | Origins read from tauri 2.12.5 and unit-tested on every OS; no real macOS or Linux app. The Windows origin (`http://tauri.localhost`) was verified on the final code (finding 4, Step 3 update) | macOS: the window loaded with the UI on an Intel Mac (reported by the owner 2026-11-18, steps not itemised; the `location.href` probe was not reported; not run on Apple Silicon). Linux: the window loaded with the UI on the owner's CachyOS laptop under Wayland (reported 2026-11-18, steps not itemised), i.e. `tauri://localhost` is allowed; the `location.href` probe was not run on either platform, accepted (unit-tested on every OS) |
| 26 | First start of this build with the owner's existing vault and `known_hosts` | The safe variant ran 2026-11-18 on the committed golden v1 fixture in a scratch folder: opens without an age prompt, bytes unchanged until the first save, `.bak` equals the original, `.device` appears after that save (Step 3, update). The owner's real files were not touched | Owner check, accepted: with the real vault, the same three observations; each existing `known_hosts` host asks once ("Confirm and connect") and then stays quiet (the per-host part ran only on a fresh scratch host) |
| 27 | **Low:** title bar icon on Linux shows a placeholder (AppImage); the taskbar icon is correct | Owner-observed on the CachyOS laptop 2026-11-18, not reproduced here. Established by the controller: `tauri-codegen` embeds as the default window icon on Linux the first `.png` of `bundle.icon` in `src-tauri/tauri.conf.json`, which is `icons/32x32.png`, and that file is the correct fernjo icon (charcoal tile, ring, yellow dot), so the embedded window icon is right. Probable cause, **unverified**: the compositor looks the title bar icon up through the app id (identifier `io.github.benjo-code.fernjo`) in a `.desktop` file, which an AppImage run without desktop integration does not provide; the taskbar showing the right icon points to a different lookup. Proposed diagnostics for the owner: note the desktop environment and session type; run `GDK_BACKEND=x11 ./fernjo_0.0.0_amd64.AppImage` (if the title bar icon is right under X11, it is the Wayland app-id lookup); try an integrated AppImage (Gear Lever or AppImageLauncher; if it is right after integration, it is the missing desktop file of an unintegrated AppImage) | Cosmetic, accepted for v0.1.0 unless the diagnostics show a code cause. A README known-limits sentence only once the cause is confirmed (not written now). Backlog entry 'Linux title bar icon placeholder'. **Status:** candidate fix in M7: the default icon is set explicitly after window creation (Linux only); owner check pending |
| 28 | **Low:** the Windows installer `fernjo_0.0.0_x64-setup.exe` showed no fernjo icon | Owner-observed on the Windows test PC 2026-11-18. Cause (read from the config and checked by building): `bundle.windows.nsis` had no `installerIcon`, so the bundler used its default NSIS icon. Fixed in code (commit `fix(packaging): give the Windows installer the app icon`: `installerIcon: "icons/icon.ico"`, test `nsis_installer_uses_the_app_icon` red then green). Effect checked locally with `pnpm tauri build --bundles nsis` (built, the installer was not run): `ExtractAssociatedIcon` on the installer built before the change returns the generic NSIS icon, after the change the fernjo icon (charcoal tile, ring, yellow dot), both images read. `icons/icon.ico` holds 16, 24, 32, 48, 64 and 256 px | **Closed 2026-11-18.** Fixed in code; re-checked on the CI-built installer of run `44378870114` (`ExtractAssociatedIcon` gives the fernjo icon, Step 5). The owner's Explorer view on the Windows PC is a glance, not required |

### Step 5: Rehearsal of the attach step

**Performed 2026-11-18 with the owner's authorisation, after the merge of PR #10 (`d0b6a5a`). Result: passed.** What ran, as reported by the controller and re-read read-only for this entry (`gh run view 44378870114`: conclusion success, jobs `build (windows)`, `build (macos-x64)`, `build (macos-arm64)`, `build (linux)` and `publish` all success; `gh release list` empty and `git ls-remote --tags origin v0.0.0` empty afterwards): tag `v0.0.0` pushed on `dev` (`d0b6a5a`), draft release `v0.0.0` created with `--verify-tag`, `gh workflow run release.yml --ref dev -f tag=v0.0.0` (run `44378870114`). The draft then held exactly six assets: `fernjo_0.0.0_aarch64.dmg` (4512018 B), `fernjo_0.0.0_amd64.AppImage` (84294136), `fernjo_0.0.0_amd64.deb` (6188230), `fernjo_0.0.0_x64-setup.exe` (4118600), `fernjo_0.0.0_x64.dmg` (4925810) and `SHA256SUMS` (454); the release stayed a draft. `gh release download v0.0.0` and `sha256sum -c SHA256SUMS` reported all 5 files OK. This also proved that `gh release upload "$TAG"` finds a draft by tag. The icon of the CI-built `fernjo_0.0.0_x64-setup.exe` was extracted with `System.Drawing.Icon.ExtractAssociatedIcon` and is the fernjo icon (charcoal tile, ring, yellow dot), so gap 28 is re-checked on the CI-built installer (the owner's Explorer view on the Windows PC remains theirs to glance at, not required). Cleanup: `gh release delete v0.0.0 --cleanup-tag --yes`, local tag removed. The text below is the plan as written before the run (kept for the procedure).

**Plan before the run.** It needed the owner's go-ahead and `release.yml` with the `workflow_dispatch` `tag` input on `dev`. The earlier plan (a draft release `v0.0.0-rehearsal`) cannot work: `tools/check-release-version.sh` and `tools/verify-installers.sh` accept only `[v]MAJOR.MINOR.PATCH`, and a draft release has no tag, so the checkout of `ref: v0.0.0-rehearsal` would fail. Procedure once both hold, with the unbumped `0.0.0` files (the pushed tag `v0.0.0` is publicly visible on this public repo until the cleanup at the end): `git tag v0.0.0 origin/dev && git push origin v0.0.0`, `gh release create v0.0.0 --draft --verify-tag --title rehearsal --notes rehearsal`, `gh workflow run release.yml --ref dev -f tag=v0.0.0`, wait for the run, check the draft's assets (installers and `SHA256SUMS`; the Linux job yields a `.deb` and an AppImage); then `gh release delete v0.0.0 --cleanup-tag --yes` and `git tag -d v0.0.0`. Not proven: that `gh release upload v0.0.0` and `gh release delete v0.0.0` find the draft by tag (the REST endpoint for a tag returns published releases only; `gh` is believed to list releases as a fallback, not verified). Until then the attach step is proven by nothing but reading the workflow.

### Step 6: Verdict

| Area | Verdict | Reasoning |
|---|---|---|
| Security review | **Go on the evidence** (the import fixture `owner-confCons.xml` is confirmed test data by the owner, 2026-11-18, gap 9) | No High finding is open (finding 11, the one High, is fixed and tested); the independent crate reviews and `/security-review` found no further blocker. Closed: the red CodeQL check (gap 1) and, 2026-11-18, gitleaks over 87 commits (`no leaks found` with the narrow `.gitleaks.toml`, gap 9), the sentinel check through a real SSH authentication (gap 10), and the real-app runs of the unlock/rollback flow (gap 23), the synced host key prompt (gap 24) and the navigation guard on the final code (gap 5), all on a binary built from `6bf5edb`. The three Mediums (gaps 2-4) and the navigation guard were fixed on 2026-11-18 by the owner's decision, with the residual limits stated in the finding rows (CI at `e47866c`: runs `44297964037`, `44297965562`, `44297963774`, `44297963639`). Still open here: the owner's check of gap 26 with the real vault (accepted); gap 25 is covered on macOS (Intel) and Linux (Wayland) only by the owner's reports, without the `location.href` probe. Claims are limited to what was run (Windows only) |
| Installers | **Go** (building, smoke tests and the attach step) | Five installers (the Linux job yields two) are built and smoke-tested on CI at the final head `408d66b` (run `44377141638`); the attach step was rehearsed on 2026-11-18 (run `44378870114`: six assets on the draft, checksums verified, gap 15 closed; the installer icon is right on the CI-built installer, gap 28 closed). macOS (a Mac), the Linux AppImage (a CachyOS laptop) and the Windows setup (the owner's Windows test PC) were installed and used on real machines, all reported by the owner 2026-11-18, steps not itemised (gaps 12, 16); the Windows installer showed no icon, fixed and re-checked on the CI-built installer (gap 28). Still open, non-blocking: the `.deb` on a real Debian or Ubuntu desktop and the Apple Silicon dmg on a real Apple Silicon Mac. Unsigned by design |
| Docs | Go | README, CHANGELOG, SECURITY and the roadmap check are consistent with the code and the evidence; the macOS install text (Intel Mac), the Linux AppImage start (Wayland) and the Windows setup are confirmed only by the owner's reports of 2026-11-18 (steps not itemised); the `.deb`, other distributions and the Apple Silicon dmg on a real Apple Silicon Mac are marked as not verified |
| Performance | Go (Windows) | Targets met on one Windows machine, re-measured on the final code `6bf5edb` (cold start median 938 ms, idle 66.9 MiB with WebView2, filter median 29.8 ms); Linux and macOS not measured (gap 17) |
| Repo settings | Go | Protection and security features as in M0 (read-only check of 2026-11-18); `workflows` has been a required check of `main` and `dev` since 2026-11-18 (added by the controller with the owner's authorisation, gap 6; the read-back of the protection was not repeated in this file) |

**Owner actions before anything else:** the manual checks on Windows, macOS and Linux are all owner-reported (below); the theme restart check (gap 21) is part of the Windows report; the stray `settings.json` (gap 22) is deleted (the question whether `owner-confCons.xml` holds real data was answered by the owner on 2026-11-18: test data only, gap 9). The Medium decisions are made and fixed (gaps 2-4) and `workflows` is a required check (gap 6). Done on 2026-11-18 on `6bf5edb`: gitleaks (gap 9, fixture confirmed as test data by the owner), the sentinel check (gap 10), the unlock/rollback flow (gap 23), the synced host key prompt (gap 24), the navigation guard on Windows (gap 5), the v1-vault first start on a fixture copy (gap 26, safe variant) and the performance re-measure. Reported by the owner on 2026-11-18, steps not itemised: the macOS manual check on a macOS 15 Intel Mac with the x86_64 dmg (gaps 12, 16 and the macOS part of 25) 'all worked'. Also reported by the owner on 2026-11-18, steps not itemised: the Linux manual check with the AppImage on a CachyOS laptop under Wayland (gaps 12, 16 and the Linux part of 25) 'all worked', with a placeholder title bar icon noted as gap 27. Also reported by the owner on 2026-11-18 from the Windows test PC (a separate gaming PC), steps not itemised: the Windows manual check 'otherwise everything worked', except that the installer had no icon (gap 28, fixed and re-checked on the CI-built installer). Done 2026-11-18 after the merge of PR #10 (`d0b6a5a`): the attach-step rehearsal (gap 15, run `44378870114`). Still the owner's, none of them a blocker by this file's own dispositions: the Explorer glance at the installer icon on the Windows PC (optional); a short real-host run (gap 13, optional); the real vault and `known_hosts` first start (gap 26, accepted); the title bar icon diagnostics (gap 27, cosmetic); the `.deb` on a real Debian or Ubuntu desktop; and the Apple Silicon dmg on a real Apple Silicon Mac (open, non-blocking, accepted for v0.1.0, the README states it).

**Overall: ready for the owner to decide on v0.1.0; no blocker is left in this file.** The attach-step rehearsal (gap 15) passed on 2026-11-18 (run `44378870114`), PR #10 is merged into `dev` (`d0b6a5a`) with the CI runs at the final head `408d66b` green, and the CodeQL (gap 1) and gitleaks (gap 9) blockers are cleared. The manual checks on Windows, macOS and Linux are all in (owner-reported on 2026-11-18, steps not itemised, so they rest on the owner's word). The real-app checks of the new flows passed on Windows, and the Mediums and the navigation guard are fixed. The roadmap criterion "Manual: installers install and start on Windows, macOS and Linux (Wayland)" is ticked on those reports (Windows PC, Intel Mac, CachyOS under Wayland). Open but not blocking (each by its own disposition above): the Explorer glance at the installer icon on the Windows PC (optional, gap 28), the Linux title bar icon diagnostics (gap 27, cosmetic), performance on Linux and macOS (gap 17), the `.deb` on a real Debian or Ubuntu desktop, the Apple Silicon dmg on a real Apple Silicon Mac (accepted, the README states it), the optional real-host run (gap 13) and the real-vault first start (gap 26). The manual checks rest on the owner's reports and are stated as such, not hidden. The release itself follows the procedure in step 8 of the reusable checklist, only on the owner's instruction.** The version files were intentionally still 0.0.0 at that point; the release commit bumps them (section "v0.1.0 release commit" below).

What may be overstated elsewhere in the evidence: "all green" refers to Windows locally and Linux/macOS/Windows CI, never to a real Windows installer run, Linux or macOS desktop of our own: those rest on the owner's reports of 2026-11-18 (steps not itemised; Linux: AppImage only, under Wayland; macOS: the Intel dmg only); the security review's real-app checks are of a pre-fix binary; the performance figures are one machine; "installers produced" says nothing about the release upload.

## v0.1.0 release commit

Date 2026-11-18. Branch `release/v0.1.0` from `dev` (`977dab4`); plan `Docs/superpowers/plans/2026-11-18-release-v0.1.0.md`. The commit bumps `[workspace.package] version` (`Cargo.toml`, with `Cargo.lock`: only the five workspace crate version lines changed) and `package.json` to `0.1.0`, turns `[Unreleased]` in `CHANGELOG.md` into `[0.1.0] - 2026-11-18`, rewords the two "not published" statements in `README.md` and sets release `0.1.0` to done in the roadmap. Gate run on this working tree (docs commit `50e368d` plus exactly those edits), on Windows, before the release commit was made:

| Command | Result |
|---|---|
| `bash tools/check-release-version.sh v0.1.0` | exit 0, "version 0.1.0 matches Cargo.toml and package.json" |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo test --workspace --locked` | exit 0, 609 passed, 0 failed, 2 ignored |
| `pnpm install --frozen-lockfile` | exit 0 |
| `pnpm test` | exit 0, 37 files, 465 tests passed |
| `pnpm lint` | exit 0 (Prettier clean, `svelte-check` 230 files, 0 errors, 0 warnings) |
| `cargo deny check` | exit 0 (advisories, bans, licenses, sources ok) |
| `bash tools/check-workflows.sh` | exit 0 |
| `bash tools/test-release-scripts.sh` | exit 0, 44/44 passed |
| `dotnet run tools/roadmap.cs -- check` | "Roadmap is valid and ROADMAP.md is up to date." (after `generate`) |

The live SSH integration tests skip locally without the throwaway container; they count only through the CI `rust` job of the release PR, not through this table.

**Release (2026-11-18).** Release PR [#12](https://github.com/benjo-code/fernjo/pull/12) (`release/v0.1.0` head `e8a450d`) merged into `main` with a merge commit, `2184295` (two parents). All checks passed, including the SSH container tests in the `rust` job, CodeQL (no new alert) and the `release.yml` dry run with its four build jobs (`publish` skipped by design). The first dry run had one red job, `build (macos-x64)` (run `44387357004`): the build and smoke test passed and only `actions/upload-artifact` failed with `Failed to CreateArtifact: Unable to make request: ENOTFOUND` (a runner network error); with the owner's go, only that job was re-run and passed, no code changed. `gh release create v0.1.0 --target main` made the tag on `2184295` and the release [v0.1.0](https://github.com/benjo-code/fernjo/releases/tag/v0.1.0) (not a draft, not a pre-release). The release run [`44390901462`](https://github.com/benjo-code/fernjo/actions/runs/44390901462) succeeded in all five jobs (`build (windows)`, `build (macos-arm64)`, `build (macos-x64)`, `build (linux)`, `publish`). The release holds six assets: `fernjo_0.1.0_x64-setup.exe` (4112475 B), `fernjo_0.1.0_aarch64.dmg` (4512251), `fernjo_0.1.0_x64.dmg` (4925926), `fernjo_0.1.0_amd64.deb` (6188562), `fernjo_0.1.0_amd64.AppImage` (84290040) and `SHA256SUMS` (454). Downloaded with `gh release download`: `sha256sum -c SHA256SUMS` reported all 5 files OK; `bash tools/verify-installers.sh 0.1.0 <dir>` exited 0 on a directory holding only the five installers (on a directory that also holds `SHA256SUMS` it exits 1 with `unexpected: SHA256SUMS`, because the script runs before that file is written). Back-merge PR [#13](https://github.com/benjo-code/fernjo/pull/13) (`main` into `dev`, 22 checks passed) merged with a merge commit, `d206a34`; `origin/main` is an ancestor of `origin/dev` and `dev` says `version = "0.1.0"`. Not verified by this release procedure (unchanged, listed above): the `.deb` on a real Debian or Ubuntu desktop and the Apple Silicon dmg on a real Apple Silicon Mac; the installers were not run again after the release, the smoke tests ran inside the release run.

## v0.1.1 result

Date 2026-11-20. Branch `release/v0.1.1` from `dev` (`6cd1672`, the M7 merge); plan `Docs/superpowers/plans/2026-11-20-release-v0.1.1.md`, design `Docs/superpowers/specs/2026-11-20-release-v0.1.1-design.md`. The commands ran on the plan commit `24148f7` plus the release edits (version bump with `Cargo.lock`: only the five workspace crate version lines changed, CHANGELOG `[0.1.1] - 2026-11-20`, README, roadmap), which were uncommitted at that moment, as for v0.1.0. The owner gave the go for the whole sequence in advance on 2026-11-20 (stop only if something goes wrong).

| Command | Result |
|---|---|
| `bash tools/check-release-version.sh v0.1.1` | exit 0, "version 0.1.1 matches Cargo.toml and package.json" |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo test --workspace --locked` | exit 0, 673 passed, 0 failed, 2 ignored (summed over the test binaries) |
| `pnpm install --frozen-lockfile` | exit 0 |
| `pnpm test` | exit 0, 42 files, 587 tests passed |
| `pnpm lint` | exit 0 (Prettier clean, `svelte-check` 238 files, 0 errors, 0 warnings) |
| `cargo deny check` | exit 0 (advisories, bans, licenses, sources ok) |
| `bash tools/check-workflows.sh` | exit 0 |
| `bash tools/test-release-scripts.sh` | exit 0, 48/48 passed |
| `dotnet run tools/roadmap.cs -- check` | first run red (`ROADMAP.md` out of date: the backlog entry below was added after `generate`); after `generate`: "Roadmap is valid and ROADMAP.md is up to date." |

The live SSH integration tests skip locally without the throwaway container; they count only through the CI `rust` job of the release PR, not through this table.

**Security review of `v0.1.0..HEAD`** (162 files, about 7200 added lines):

- Independent review by a fresh reviewer (read-only, the code and the "v0.1.0 security review" areas as the brief, no conclusions given): **no High or Medium finding**. Areas examined and found sound: the fingerprint check and `reload_tree`, capped reads and the vault KDF cap, the hardened vault and `known_hosts` writers, `known_hosts` multi-host lines, `move_nodes`, import limits and the export target check, session end classification, the close dialog, the keyboard-interactive cap and the agent sign timeout, nav guard and CSP (unchanged), `release.yml` and `tools/check-no-build-paths.sh`, the frontend (no `{@html}`, `innerHTML`, `eval` or dynamic URLs), no new command returns a secret. The review did not run tests or the app, and could not verify the real-runner effect of the path remap, the Unix-only symlink tests or the Windows keychain modifier.
- `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length`: `0`.
- gitleaks v8.30.1 via Docker with the repo's `.gitleaks.toml` over the history: 18 commits scanned, `no leaks found`.
- M7-touched items by their own tests, all in the green `cargo test` run above: `no_response_contains_a_secret`, `command_table_covers_every_tauri_command`, `webview2_arguments_keep_wry_defaults_and_turn_off_the_component_updater`, the `fernjo-vault` KDF cap and atomic write tests, the `fernjo-import` limit tests (the Unix-only symlink and directory-fsync tests run in CI on Linux, not here). Release-binary hygiene: the dry run of PR #16 (run `44722229377`) passed "Check the binary for build paths" in all four build jobs.
- Low findings and their dispositions:
  1. `connections.json`, `settings.json` and export writers still use a fixed `<file>.tmp` name that follows a planted symlink (pre-existing, documented in `Docs/DECISIONS.md` "M7: connections.json fingerprint check" with a backlog item): accepted for this release; needs write access to the data folder.
  2. `sanitize_nodes` does not clean `settings.username` of JSON and backup imports (new, small): backlog entry "Clean the username of JSON and backup imports" in `Docs/roadmap.json`; plain text in the UI, no code execution or secret exposure.
  3. `--disable-component-update` is a Chromium switch outside Microsoft's documented list (informational): accepted; re-measure after a major runtime update (as in `CLAUDE.md`).
  4. `clear_pending` uses `try_lock`, so a page reload during an `import_inspect` or `import_apply` may leave the pending file until that command ends (new, benign): accepted; secrets stay in Rust and `import_apply` clears it afterwards.

**Known gaps**

| # | Gap | Disposition |
|---|-----|-------------|
| 1 | M7 owner-machine manual checks on Windows, macOS and Linux (quit dialog and destroy path, Cmd+Q, agent confirmation per signature, discoverability walk-through, and the others in the roadmap block "Open manual checks (owner)") | Accepted for this release (owner waiver 2026-11-20); still worth running |
| 2 | Linux title bar icon attempt (`setup` hook) | Unproven until the owner looks at the CachyOS laptop; cosmetic; CHANGELOG says "unconfirmed" |
| 3 | Apple Silicon dmg and the `.deb` on real hardware | Accepted, README says so |
| 4 | SSH container tests | Count only through the CI `rust` job of the release PR (recorded in the evidence) |
| 5 | Release dry run and the release run of this release | Done, see the evidence lines under "Release (2026-11-20)" |
| 6 | Low findings 1 to 4 above | Accepted or backlog, see their dispositions |

**Verdict**

| Area | Verdict | Reasoning |
|---|---|---|
| Security review | Go | No High or Medium finding; alerts 0; gitleaks clean; four Low findings with dispositions |
| Installers | Go on the dry run of PR #16 | Four build jobs green with the build-path check and smoke tests; the five installers and `SHA256SUMS` are checked after the release (evidence below) |
| Docs | Go | README, CHANGELOG, roadmap and this file match the code and the evidence; unverified items are named as such (gaps 1 to 3) |
| Performance | Go (Windows) | Unchanged since the M7 measurements in `Docs/performance.md`; not re-run for this release; Linux and macOS not measured |
| Repo settings | Go | Required checks of `main` and `dev` as before; this release changes no setting |

**Overall: no blocker for v0.1.1.**

**Release (2026-11-20).**

- Release PR [#17](https://github.com/benjo-code/fernjo/pull/17) (`release/v0.1.1`, head `cf3ccb3`) merged into `main` with a merge commit, `4d5590d` (two parents: `2184295` and `cf3ccb3`); `main` then holds version `0.1.1`. All checks passed: `roadmap`, `rust` (including the SSH container tests: the steps "Start the SSH test server" and "Run cargo test --workspace" succeeded; CI fails when the server is missing), `ui`, `tauri-build`, `cargo-deny`, `workflows`, both CodeQL `analyze` jobs and the `CodeQL` result (no new alert), and the `release.yml` dry run [44747721142](https://github.com/benjo-code/fernjo/actions/runs/44747721142) with its four build jobs (`publish` skipped by design). The step "Check the binary for build paths" succeeded in all four build jobs (checklist step 8). Open code-scanning alerts after the merge: 0.
- Release [v0.1.1](https://github.com/benjo-code/fernjo/releases/tag/v0.1.1) created with `gh release create v0.1.1 --target main` (notes from the CHANGELOG section); the tag points at `4d5590d`. `release.yml` run [44749438942](https://github.com/benjo-code/fernjo/actions/runs/44749438942): `build (windows)`, `build (macos-x64)`, `build (macos-arm64)`, `build (linux)` and `publish` all `success`.
- Assets: `fernjo_0.1.1_x64-setup.exe`, `fernjo_0.1.1_aarch64.dmg`, `fernjo_0.1.1_x64.dmg`, `fernjo_0.1.1_amd64.deb`, `fernjo_0.1.1_amd64.AppImage` and `SHA256SUMS`. Downloaded into an empty folder: `sha256sum -c SHA256SUMS` reported `OK` for all five; `bash tools/verify-installers.sh 0.1.1 <dir>` exits 0 on a folder that holds only the five installers (it reports `SHA256SUMS` as unexpected when run in the download folder, because the workflow runs it before that file exists); `gh release view`: not a draft, not a pre-release, tag `v0.1.1`, target `main`.
- Back-merge PR [#18](https://github.com/benjo-code/fernjo/pull/18) (`main` into `dev`) merged with a merge commit, `ec94bd7`; `origin/main` is an ancestor of `origin/dev`, which holds version `0.1.1`. All its checks passed.

Still unverified after the release: the waived owner checks (gap 1), the Linux title bar icon (gap 2), the Apple Silicon dmg and the `.deb` on real hardware (gap 3). The installers were built and smoke-tested on CI runners; the downloaded files were checked by checksum and name only, not installed on a machine of ours.

## v0.2.0 result

Date 2026-11-21. Branch `release/v0.2.0` from `dev` (`09d08b7`, the M8 docs commit), merged with `dev` after the fix PR #25 (`b46508d`, see the security review below); plan `Docs/superpowers/plans/2026-11-21-release-v0.2.0.md`, design `Docs/superpowers/specs/2026-11-21-release-v0.2.0-design.md`. The commands ran on the merge commit `3f07831` plus the release edits (version bump with `Cargo.lock`: only the six workspace crate version lines changed, CHANGELOG `[0.2.0] - 2026-11-21`, README, SECURITY.md, roadmap), which were uncommitted at that moment, as for v0.1.1. The owner gave the go for the irreversible steps on 2026-11-22, after the report of this section: merge to `main`, release, back-merge, and (by delegating the decision to the recommendation to dismiss) the dismissal of the CodeQL alerts #122 to #127; the owner also accepted the two Medium findings on the same terms and declined the optional installer check. The release day is 2026-11-22 (CHANGELOG and roadmap date).

| Command | Result |
|---|---|
| `bash tools/check-release-version.sh v0.2.0` | exit 0, "version 0.2.0 matches Cargo.toml and package.json" |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo test --workspace --locked` | exit 0, 794 passed, 0 failed, 2 ignored (summed over the test binaries) |
| `pnpm install --frozen-lockfile` | exit 0 |
| `pnpm test` | exit 0, 52 files, 689 tests passed |
| `pnpm lint` | exit 0 (Prettier clean, `svelte-check` 255 files, 0 errors, 0 warnings) |
| `cargo deny check` | exit 0 (advisories, bans, licenses, sources ok; the unmatched Linux-only ignore entries warn on Windows) |
| `bash tools/check-workflows.sh` | exit 0 |
| `bash tools/test-release-scripts.sh` | exit 0, 48/48 passed |
| `dotnet run tools/roadmap.cs -- check` | "Roadmap is valid and ROADMAP.md is up to date." |

The live SSH integration tests skip locally without the throwaway container (they count only through the CI `rust` job of the release PR). The RDP tests that need a host (`cargo test -p fernjo-rdp --test connect` with `FERNJO_TEST_RDP_ADDR`: NLA, session, damage, resize, clipboard) skip locally; their only evidence is the owner's run of 2026-11-21 (14 passed from the Mac against a Windows 11 host), made **before** the fix below.

**Security review of `v0.1.1..HEAD`** (90 files, about 10,000 added lines; static review, no tests or app run by the reviewer):

- Independent review by a fresh read-only reviewer (the code, the v0.1.0 review areas and the RDP areas as the brief, no conclusions given):
  1. **High, fixed:** `ironrdp_tls::upgrade` (ironrdp-tls 0.3.0) uses a verifier that also accepts TLS handshake signatures, so the certificate pin (a hash of a public certificate) could be passed by a server that only replays the real certificate; with a TLS-only server that exposes the user name and password, with NLA the NTLM response. Confirmed in the library source. Fixed in PR #25 (`fix(rdp): check the TLS handshake signature ...`, merged into `dev` as `b46508d`): the connect uses `upgrade_with_certificate_validation_callback_for_endpoint` with a callback that accepts chain, name and expiry failures (self-signed is normal) while the handshake signature is still checked. Test `a_server_that_cannot_sign_for_its_certificate_fails_the_handshake_before_any_prompt` (fake server `Behaviour::ImpersonatedTls`) failed before the change (the connection went past the certificate decision) and passes after; the whole suite is green (794). The fix was **not** reviewed again by a fresh reviewer, and it is **not verified against a real Windows host** (the fake server uses an ECDSA certificate, Windows presents RSA): owner check, `cargo test -p fernjo-rdp --test connect` plus one connection from the app. Decision text: `Docs/DECISIONS.md` "M8 RDP TLS handshake signature check".
  2. **Medium, open (owner to accept):** a hostile RDP server can make the client buffer unbounded data on a static virtual channel (ironrdp-svc reassembly has no cap; the 1 MiB clipboard cap applies after reassembly). Not fixable here without an upstream change; mitigation: clipboard off for untrusted hosts. Backlog "RDP: cap static channel reassembly"; named in the CHANGELOG. This one is the reviewer's claim and was not verified by us in the library source.
  3. **Medium (design), open (owner to accept):** the RDP clipboard is on by default and syncs the local clipboard to the remote host when the desktop gets focus; the remote side can overwrite the local clipboard. Backlog "RDP clipboard default and indicator"; named in the CHANGELOG.
  4. Low, backlog "RDP review Low items" (no-secret guard has no RDP user or domain sentinel, password in IronRDP's plain `String` config, desktop area not clamped, `app_menu.rs` temp name, `.bak` copy), plus the stalled-server close in "RDP: cap static channel reassembly"; `ironrdp-tls` writes TLS secrets to `SSLKEYLOGFILE` when that variable is set (local only, accepted).
  Areas examined and found sound: secrets in `ConnectParams`, `RdpError` and prompts; the connect order (credentials only after the certificate decision); the pin file's I/O; desktop size checks; webview surface, CSP and capabilities unchanged, no `{@html}`, `innerHTML` or `eval`; host validation for RDP; the `.desktop` writer; schema 3 migration; mRemoteNG RDP fields. The `rsa` change from 0.10.0 to `0.10.0-rc.18` (IronRDP's `picky` pins it, so SSH RSA signing runs on it too) is a real downgrade; accepted by the owner on 2026-11-20 and stated in the CHANGELOG.
- `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length`: `6`: #122 to #127 (`rust/hard-coded-cryptographic-value`, made-up sentinel passwords in test code of `fernjo-rdp` and `src-tauri/src/sessions/rdp/tests.rs`; each line was read and is a literal inside `#[cfg(test)]` or `tests/`). They need the owner's word to be dismissed as "used in tests"; until then the release PR's CodeQL check would report them as new.
- gitleaks v8.30.1 via Docker with the repo's `.gitleaks.toml` over the history: `no leaks found`, before and after the fix commit (Docker Desktop had to be started first).
- M8-touched items by their own tests, all in the green `cargo test` run: `no_response_contains_a_secret` and `command_table_covers_every_tauri_command` (they list `rdp_input` and `rdp_clipboard`), the `fernjo-rdp` unit tests and the fake-TLS-server tests (prompt order, timeouts, failure codes, the new handshake test), `webview2_arguments_keep_wry_defaults_and_turn_off_the_component_updater`. `cargo deny check` passes with the three new ignores of M8 (`RUSTSEC-2023-0071`, `RUSTSEC-2023-0089`, `RUSTSEC-2026-0441`, each with a reason in `deny.toml`).

**Known gaps**

| # | Gap | Disposition |
|---|-----|-------------|
| 1 | RDP never run in a release build or an installer (the owner's run used `pnpm tauri dev`); the dry-run installers prove start-up only | Accepted for this release: the owner declined the installer check on 2026-11-22; CHANGELOG and README say "development builds" |
| 2 | The TLS handshake fix against a real Windows host (RSA certificate) | Accepted for this release, owner check right after it (`cargo test -p fernjo-rdp --test connect` with `FERNJO_TEST_RDP_ADDR`, or one connection); if every RDP connection fails with `tls_failed` the fix is the first suspect (CHANGELOG says it is untried on a Windows host); see finding 1 |
| 3 | Windows Server with NLA, `DOMAIN\user` names | Accepted, README says "not tried" |
| 4 | Clipboard mechanism per web view | Accepted, README says it depends |
| 5 | Two unexplained `spike_bench` lines | Accepted, no effect on the shipped path |
| 6 | M7 owner checks still waived | Accepted (owner waiver 2026-11-20) |
| 7 | Linux title bar icon; the new AppImage menu offer untried by the owner | Unproven, cosmetic; CHANGELOG says "not confirmed yet" |
| 8 | Apple Silicon dmg and `.deb` on real hardware | Accepted, README says so |
| 9 | `rsa` release candidate (`RUSTSEC-2023-0071` ignore) | Accepted by owner decision 2026-11-20, revisit at every IronRDP update |
| 10 | Medium findings 2 and 3 above | Accepted for this release (owner, 2026-11-22, on the recommendation); backlog entries and CHANGELOG text |
| 11 | CodeQL #122 to #127 | Dismissed as "used in tests" on the owner's go of 2026-11-22 (Task 4 of the plan) |
| 12 | SSH container tests | Count through the CI `rust` job of the release PR |

**Verdict**

| Area | Verdict | Reasoning |
|---|---|---|
| Security review | Go, with named gaps | The High finding is fixed and tested against the fake server; the two Medium findings are accepted by the owner and documented; the fix has no second review and no real-host run (gap 2) |
| Installers | Go on the dry run | Judged by the dry run of the release PR (evidence added after the release); RDP in an installed build unverified (gap 1, accepted) |
| Docs | Go | README, CHANGELOG, SECURITY.md, roadmap and this file match the code and the evidence; unverified items are named as such |
| Performance | Not re-run | The M6 and M7 measurements in `Docs/performance.md` were taken before RDP; no claim is made for v0.2.0 |
| Repo settings | Go | Required checks of `main` and `dev` as before; this release changes no setting |

**Overall: no unfixed High finding; no blocker for v0.2.0 after the owner's acceptance of 2026-11-22 (Mediums, gaps 1 and 2) and the dismissal of the alerts.**

**Release (2026-11-22).**

- Fix PR [#25](https://github.com/benjo-code/fernjo/pull/25) (TLS handshake signature check) merged into `dev` (squash, `b46508d`) after green checks. Release PR [#26](https://github.com/benjo-code/fernjo/pull/26) (`release/v0.2.0`, head `9e1fe53`) merged into `main` with a merge commit, `0cf988f` (two parents: `4d5590d` and `9e1fe53`); `main` then holds version `0.2.0`. All checks passed: `roadmap`, `rust` (the steps "Start the SSH test server" and "Run cargo test --workspace" succeeded, so the SSH container tests ran in CI), `ui`, `tauri-build`, `cargo-deny`, `workflows`, both CodeQL `analyze` jobs and the `CodeQL` result, and the `release.yml` dry run [44959996563](https://github.com/benjo-code/fernjo/actions/runs/44959996563) with its four build jobs (`publish` skipped by design). The step "Check the binary for build paths" succeeded in all four build jobs (checklist step 8), and the installer smoke tests succeeded (Linux and macOS arm64 and x64 through the Linux and macOS step, Windows through its own). The six CodeQL alerts #122 to #127 were dismissed as "used in tests" on the owner's go before the PR was opened; open alerts after the merge and after the back-merge: 0.
- Release [v0.2.0](https://github.com/benjo-code/fernjo/releases/tag/v0.2.0) created with `gh release create v0.2.0 --target main` (notes from the CHANGELOG section); the tag points at `0cf988f`. `release.yml` run [44961370122](https://github.com/benjo-code/fernjo/actions/runs/44961370122): `build (windows)`, `build (macos-x64)`, `build (macos-arm64)`, `build (linux)` and `publish` all `success`.
- Assets: `fernjo_0.2.0_x64-setup.exe`, `fernjo_0.2.0_aarch64.dmg`, `fernjo_0.2.0_x64.dmg`, `fernjo_0.2.0_amd64.deb`, `fernjo_0.2.0_amd64.AppImage` and `SHA256SUMS`. Downloaded into an empty folder: `sha256sum -c SHA256SUMS` reported `OK` for all five; `bash tools/verify-installers.sh 0.2.0 <dir>` exits 0 on a folder that holds only the five installers; `gh release view`: not a draft, not a pre-release, tag `v0.2.0`, target `main`.
- Back-merge PR [#27](https://github.com/benjo-code/fernjo/pull/27) (`main` into `dev`) merged with a merge commit, `20f2bc1`; `origin/main` is an ancestor of `origin/dev`, which holds version `0.2.0`. All its checks passed.

Still unverified after the release: an RDP session in an installed build (gap 1, owner declined the installer check), the TLS handshake fix against a real Windows host (gap 2; if every RDP connection fails with `tls_failed`, suspect it first), Windows Server (gap 3), and the other gaps of the table above (4 to 9). The Medium findings 2 and 3 are accepted and in the backlog. The installers were built and smoke-tested on CI runners; the downloaded files were checked by checksum and name only, not installed on a machine of ours.

## v0.3.0 security review

Scope: branch `feature/m11-hardening-security` at commit `8c7d1d7`, review date 2026-11-25 (M11, Task 16 and Task 17). Eight areas were reviewed independently: vault and data at rest (prefix V), SSH (S), RDP (R), import, export and backup (I), sync and hub (Y), session manager and IPC (P), webview and secrets boundary (W), release workflow and scripts (C); a ninth pass reviewed the diff `git diff v0.2.0...HEAD` (D); the Step 4 checks ran on the same commit. Each reviewer was fresh, read-only and on opus, and was given the M11 threat model (`Docs/DECISIONS.md` "2026-11-24 – M11 threat model"), its area files, the severity scale (High: secret disclosure, code execution, authentication bypass or data loss reachable by an adversary of the model; Medium: denial of service or integrity loss needing an unusual position, or a missing defence layer; Low: hardening, local write access or a user mistake) and the list of items already fixed or accepted, but not each other's output. Probes ran in scratch folders outside the repository. Severities are the reviewers' unless a controller ruling is shown ("Reviewer: X; ruling: Y"). Duplicates are merged into one row naming every source id. Rows 21 to 80 continue the numbering of the v0.1.0 review.

### Checks (2026-11-25, at `8c7d1d7`)

| Check | Result |
|---|---|
| `cargo deny check` | exit 0: advisories, bans, licenses, sources ok (67 duplicate-crate warnings only); but see row 77 for the `unmaintained` scope |
| `pnpm audit --prod` | "No known vulnerabilities found" |
| `gh api repos/benjo-code/fernjo/dependabot/alerts?state=open` | 1 open: `glib` GHSA-wrw7-89jp-8q8g (Linux GTK3 via Tauri), known since M0 (v0.1.0 finding 7), accepted |
| `gh api repos/benjo-code/fernjo/code-scanning/alerts?state=open` | 0 open (covers `dev` and `main` only; the M11 branch is not pushed yet, so its new fixture keys and test sentinels are not yet scanned by CodeQL) |
| `bash tools/check-workflows.sh` | exit 0 (but see row 69 for forms it misses) |
| gitleaks v8.30.1 (Docker, `.gitleaks.toml`, git mode over the branch history) | 65 commits scanned, "no leaks found" (but see row 74 for the UI allowlist) |

Secrets check (reviewer W, by reading): all 19 commands added since v0.2.0 have a `table()` entry (67 registered handlers = 61 `table()` commands + 6 `APP_HANDLE_EXEMPT`); `sync.json`, `sync-base.json` and the envelope's clear part (magic, version, group, `seq`, nonce) hold no secret; the app installs no logger and has no `println!`/`dbg!`/`console.*` in app code (two `log::debug!` in `crates/fernjo-rdp/src/tls.rs` carry host and rustls error only); error texts carry codes and fixed or local text. Sound.

### Findings

| # | area | finding | severity | decision | fixed in |
|---|------|---------|----------|----------|----------|
| 21 | Data at rest / SSH | **Symlink at the target name is followed** (D1, V1, I1, Y3, S1). `fernjo_fs` `keep_backup` opens the target with `File::open` and `read_capped` opens through links; `KnownHosts::read` uses plain `fs::read`. A writer of the synced data folder (adversary 5) on Linux or macOS with a sync tool that carries symlinks replaces `known_hosts` with a link to any file the user can read (`~/.ssh/id_ed25519`, a token file). At the next "Trust always" or "Replace" (`apply_pending_trust`; the writer can provoke one by repointing a connection), `KnownHosts::modify` reads the target, appends the host line and `write_atomic` leaves a regular `known_hosts` with the secret plus a `.bak` copy of it, both synced back to the attacker. Same for `settings.json` in the default data folder at any settings change (into `settings.json.bak`). `connections.json` and `vault.fernjo` are safe only through their fingerprint and header guards. Side effects: a link to `/dev/zero` makes every connect read without bound (the known "known_hosts read uncapped" item becomes free to trigger), a link to a FIFO blocks the opener, the `keep_backup` copy is unbounded. The M11 Tasks 2 to 5 fix covered the `.tmp` and `.bak` names only, so it was incomplete for this vector. Proved with a hard link on Windows (no symlink privilege); the symlink variant is standard `std::fs` behaviour, **unconfirmed on a real Unix box**. | Reviewers: High (D1, S1), High conditional (I1), Medium (V1, Y3); ruling: **High** (secret disclosure reachable by a threat-model adversary) | fixed in M11 | 399b7b4, 4e85ce8, 26b95a4 |
| 22 | SSH | **A server that stops reading freezes the tab; closing leaks the socket and tasks** (S2). `client_config` sets no `inactivity_timeout`; russh's `run_inner` then waits on a pending flush forever and never polls keepalive. An accepted hostile server (adversary 1) stops reading after login: the tab stays "connected" with a frozen terminal, `Session::write` blocks once russh's command channel is full, and on tab close `pump` hangs in `handle.disconnect`, so the TCP socket, the russh task, `pump`, `write_ops` and the queued input leak; repeated reconnects pile up. Probe: with keepalive at 1 s the socket was still ESTABLISHED 60 s after close. A re-key-then-silence variant is inferred, not probed. SSH counterpart of the RDP write timeout of M11 Task 7. | Medium | fixed in M11 (bounded close, socket kept and shut down, writes race the session end, server-opened channels refused with row 23; the inactivity timeout was dropped because it cut healthy sessions after a Windows sleep, see DECISIONS "M11 SSH: a server that stops reading"); a frozen tab is not detected automatically: accepted by the owner 2026-11-25 (backlog "Detect a frozen SSH tab") | 8c7f938, 578f0b6 |
| 23 | SSH | **Server-opened channels are accepted and kept without limit** (S3; extends the known "server-opened channels" item). `ClientHandler` overrides only `check_server_key`, so russh's defaults accept every `server_channel_open_*` (session, x11, agent, forwarded-tcpip, direct-tcpip, streamlocal) and keep each channel until the server closes it. An accepted hostile server opens channels in a loop: probe 50 000 opens took memory from 14.5 MB to 373 MB and loop cost grew superlinearly, for the whole app process. The channels do not confuse the session and do not reach the agent. | Medium | fixed in M11 | 8c7f938 |
| 24 | SSH | **The synced `known_hosts`, not this device's confirmed file, steers the host key algorithms and the prompt kind** (S4). `Session::connect` builds `restrict_host_key_algorithms` from `known_hosts.stored_algorithms`; `decide` never consults `known_hosts.confirmed` for `Unknown`, and `decide_synced` lists only confirmed keys of the same algorithm. A data-folder writer plus a machine in the path can delete the host's lines (plain first-contact prompt) or add an ECDSA line ahead of the confirmed ed25519 one (mild "came from sync" prompt with no previous fingerprint); either way the changed-key warning is downgraded and the stored password goes to the man in the middle after "Connect". | Reviewer: Medium (owner may grade Low); ruling: Medium (integrity loss needing folder write plus interception) | fixed in M11 (design change: owner acknowledgement: rotating a server's host key raises the changed-key prompt on the other devices, and there is no forget-host UI) | 6068c02 |
| 25 | RDP | **Fast-path update fragments are reassembled without bound** (R1). `channel_cap::check_frame` passes every `Action::FastPath` frame; IronRDP's `CompleteData::process_data` appends every `Fragmentation::Next` to one `Vec` and never enforces the advertised `MultifragmentUpdate` 8 MiB. An accepted hostile server (adversary 2) sends one `First` and endless `Next` updates and the app process runs out of memory. Same class as v0.2.0 Medium 2; confirmed in the IronRDP source, not run against a live server. | Medium | fixed in M11 | e7e0784 |
| 26 | RDP | **Pointer cache index and pointer size unbounded** (R2). IronRDP's `PointerCache` is a `HashMap` that accepts every `u16` cache index although the client advertises 32 entries, and `decode_pointer` expands about 32x (probe: a 31,760-byte pointer PDU became a 1,015,808-byte bitmap). An accepted hostile server fills 65,536 entries with large pointers: gigabytes within seconds of LAN traffic, freed only at reactivation or session end. | Medium | fixed in M11 | e7e0784 |
| 27 | RDP | **The TLS-only fallback sends the plaintext password to a man in the middle whose certificate the user accepted** (R3). `build_config` sets `enable_tls: true` next to CredSSP, and the Client Info PDU carries the stored or typed password whatever protocol the server picked. A machine in the path answers X.224 with `PROTOCOL_SSL` only (off-the-shelf tools do this) and presents its own certificate; on first use, or after "Replace" (Windows regenerates its self-signed certificate, which trains people to accept), the user name, domain and vault password reach the attacker in TLS. With NLA the same attacker gets only a NetNTLMv2 response. The M8 limit "a MITM downgrade is bounded by the pinned certificate" holds only while a pin exists and is never replaced, and the threat-model cell for adversary 2 overstates what CredSSP gives a server; the `connect.rs` comment is also inaccurate. | Reviewer: Medium (arguably High); ruling: Medium (same trust-on-first-use exposure as SSH password auth, a missing defence layer) | owner decided 2026-11-25: require NLA; fixed in M11 (a TLS-only or standard-RDP-security server is refused with `nla_required` before TLS and before any prompt; no per-connection opt-in, backlog "RDP: allow servers without NLA per connection"; `Docs/DECISIONS.md` "M11 RDP: NLA required, TLS-only servers refused") | 6ec6bbf, 496f6f9 |
| 28 | Import / core / sync | **JSON is parsed into `serde_json::Value` before any shape check, about 98x memory per input byte** (I2). `connections::plan` (import), `persist::read_file` (every start and `Store::reload`), `settings.rs` and `backup::open` all call `serde_json::from_slice::<Value>`. A hostile 32 MiB connections file of `[{"":0},…]` peaks at 3.1 GiB before `not_this_format` (measured); a synced-folder writer can put the same junk under an unknown key of a valid `connections.json` (up to 64 MiB, about 6 GiB extrapolated) and the app aborts on allocation at every start, with no `.bak` fallback because the parse succeeds. The same pattern in `fernjo-sync` `snapshot.rs` is **unconfirmed** (seen, not measured). | Medium | fixed in M11 | f473b9d, 67934e0 |
| 29 | Sync / vault | **`adopt_merged` accepts an older head vault** (Y1). `Vault::adopt_merged` calls `open_foreign` without a generation check and installs the head's header. A hostile peer (adversary 4: a lost device with hub access and the sync key, not the current master password) pushes an older genuine `vault.fernjo`; if this device also changed its vault, the both-changed merge takes the old header: entries added since are dropped silently on every device, the vault is wrapped under the old master password again, a KDF raise is undone, and no `rolled_back` appears because the new generation is above the mark. Contradicts `Docs/sync-format.md` V5. Confirmed with a probe (`adopt_file(old)` → `rolled_back`, `adopt_merged(old)` → Ok, then only the old password unlocks). | Medium | fixed in M11 | 7fedd61 |
| 30 | Sync | **Sync pushes `vault.fernjo` from disk without the header guard; re-seed and setup push it without parsing** (D2, Y2). `AppPort::read` uses `Vault::file_bytes` (a plain capped disk read) and `apply` compares disk with disk; `plan_vault` keeps the local side when only it changed; `reseed` and `setup` push `local.vault.file` without `inspect_file`. A data-folder writer replaces `vault.fernjo` with an older copy or a foreign vault: locally the header guard would refuse every save, but the next sync run pushes the planted file as the new head. Locked peers write the older file, a foreign id replaces the peer's vault (locked), unlocked peers are stuck on `rolled_back`; with re-seed or setup an unparsable file stops every peer with `snapshot_invalid`. Integrity and availability loss group-wide, no disclosure. | Medium | fixed in M11 | 7fedd61 |
| 31 | Session manager / UI | **Bracketed-paste breakout; a background RDP tab can set what gets pasted** (P1). `TerminalController.paste` and xterm's own paste handler pass the text unfiltered; xterm 6.0.0 `bracketTextForPaste` wraps it without removing an embedded `ESC[201~`. `RdpView.svelte` writes remote clipboard text to the OS clipboard even while the tab is hidden, and `fernjo-rdp` `clipboard::from_remote` keeps ESC and other controls. A hostile RDP server (adversary 2, clipboard on by the accepted default) plants `ls` + `ESC[201~` + CR + a command; when the user pastes into an SSH tab, the rest runs as typed input on another host (with bracketed paste off every CR runs a line). Also works for any hostile copied text. Whether `writeText` needs no gesture in the real app is **unconfirmed**. | Medium | fixed in M11 | 4c481b6, bfaece9 |
| 32 | Release | **Dependabot has no cooldown, and `dev` requires 0 approving reviews** (C1). `.github/dependabot.yml` opens a PR for a just-published version at once; PRs are merged once CI is green. A compromised npm package (bundled into the webview, adversary 7) or crate can reach a release within days. | Medium | fixed in M11 (the cooldown takes effect after the merge to `dev`); required reviews on `dev`: left off and replaced by the rule that only the owner merges Dependabot pull requests (owner, 2026-11-25; `CLAUDE.md` "Git & branches") | 32e66d7 |
| 33 | Vault (auto-lock) | **A heartbeat after a long sleep cancels the overdue auto-lock** (V2). `IdleTracker::note` resets both clocks; on wake the idle thread can still have up to 5 s of `TICK` left, and a pointer or key event in that window keeps the vault unlocked although the user was away far past the limit. The test `activity_resets_both_clocks` encodes this, against the doc comment's own promise. | Low | fixed in M11 | dc591ac |
| 34 | Data at rest | **`Store` takes the fingerprint from a second read** (V3). `persist::load` returns the tree and `persist::fingerprint` reads the file again, so a sync tool that replaces `connections.json` between the two reads leaves tree A with fingerprint B; the next save overwrites B unnoticed, the lost update the M7 guard exists to prevent. Narrow window. | Low | fixed in M11 | 3b64bdc |
| 35 | Data at rest | **Device-local `settings.json` sits in the default data folder** (V4). If the default folder is synced, a peer or folder writer can switch off `vaultAutoLockMinutes` silently, set `dataDir` to a folder it prepared (effective at next start) or change other preferences; devices also overwrite each other's choices. Separately, any unusable `settings.json` turns the user's auto-lock off for the run with only the generic note. | Low | accepted by the owner 2026-11-25. Remaining risk: whoever syncs the default folder lets a writer of it change this device's security settings; moving the file is not small. The "auto-lock is off" note for an unusable file is the backlog item "Note when auto-lock is off because settings.json is unusable" | - |
| 36 | Vault | **Locking keeps decrypted import secrets, and the lock path reads the data key from the keychain** (V5). `vault_lock` (also from the idle thread) leaves `AppState.pending` with a decrypted backup or mRemoteNG plan in memory; `view` calls `keystore.get` (the 32-byte data key) under the vault mutex just to report `autoUnlock`, on every lock and `vault_status`. A Secret Service or macOS keychain prompt there would hold the vault mutex (**unconfirmed** whether one appears). | Low | fixed in M11 (known limit, accepted by the owner 2026-11-25: a plan inspected while the vault is locked stays pending until the page loads again, it is applied or cancelled) | fa22569 |
| 37 | Vault / sync | **A locked device writes an older-generation head over its vault** (V6). `Vault::adopt_file` (locked branch) cannot read the body and so has no generation check (documented in its doc comment); the lower generation shows only at the next unlock (`rolled_back`), by which time the newer file lives only in `vault.fernjo.bak`. Only a trusted peer can produce such a head. The threat-model cell "vault heads below the device's generation mark are refused" overstates this. | Low | fixed in M11 (threat-model cell corrected); the behaviour itself: accepted by the owner 2026-11-25 (the newer local file is one save away from gone until the next unlock; only a trusted peer can produce such a head) | 7fedd61 |
| 38 | Data at rest | **No ACL hardening of the data folder on Windows** (threat-model weak cell). The folder inherits the profile ACLs; Unix gets 0600/0700 since v0.1.0. | Low | accepted by the owner 2026-11-25. Remaining risk: an account that can already read the user profile (administrator, backup software) can read the tree and the encrypted vault | - |
| 39 | SSH / session UI | **Keyboard-interactive text from the server looks like fernjo's own dialog** (S5, P3). `cap_ki_round` passes the server's name, instructions and prompt labels into `SecretsPrompt.svelte` under the fixed title "Authentication required", without `user@host` and without marking the text as the server's; `echo` can show typed text in clear. An accepted server can imitate the vault or key-passphrase prompt and phish the master password. | Low | fixed in M11 | 6ad54b5 |
| 40 | SSH | **`known_hosts` file I/O blocks async workers** (S6). `KnownHosts::read`, `decide` and `apply_pending_trust` run synchronously on `tauri::async_runtime`; a FIFO named `known_hosts` (local write access) or a hung SMB share blocks one worker per connect attempt until the shared runtime stalls (sync, Argon2 commands, sessions). `read_capped` alone would not help (opening a FIFO blocks). | Low | fixed in M11 (FIFO refused, file I/O off the async workers); a hung network share: accepted by the owner 2026-11-25 (the read keeps one blocking thread until the share answers) | 399b7b4, 4e85ce8 |
| 41 | SSH | **russh buffers outgoing data without bound when the peer reads nothing** (S7). `write_ops` releases the `InputBudget` reservation when `session.write` returns, and russh keeps pulling commands while its channel is non-empty, so a writer that never pauses (mainly a webview script calling `session_input`) grows memory inside russh (probe: 575 MB accepted in 4 s, server got 0 bytes). | Low | accepted by the owner 2026-11-25. Remaining risk: a webview script (assumption 4) can grow memory while a server does not read, and nothing bounds the time except closing the tab (the inactivity timeout of row 22 was dropped, see `Docs/DECISIONS.md` "M11 SSH: a server that stops reading") | - |
| 42 | SSH / data folder | **No binding of a credential to a host** (threat-model weak cell). A data-folder writer can swap the hosts of two connections the device already trusts, so credential A goes to host B without a prompt. | Low | accepted by the owner 2026-11-25. Remaining risk: needs folder write plus two trusted hosts; host B's operator receives credential A (v0.1.0 finding 16 limits) | - |
| 43 | SSH | **russh session task and socket leaked on a pre-key-exchange timeout** (implementation finding, M11 Task 12): a handshake given up before the key exchange left the socket and the russh task alive. Real, reproduced in Task 12. | Low | fixed in M11 Task 12 (`HandshakeSocketGuard` shuts the socket down on give-up) | 99385de |
| 44 | RDP | **Remote clipboard events bypass the session's flow control** (R4). `sessions/rdp.rs` `forward` sends each `SessionEvent::Clipboard` straight to the sink without credit, IronRDP's cliprdr forwards unsolicited format data responses, and Tauri parks large channel bodies in a map until the webview fetches them. A hostile server with clipboard on streams responses of up to 1 MiB text each; whether a real webview falls behind far enough to matter is **unconfirmed**. | Low | fixed in M11 | 2a34327 |
| 45 | RDP | **Password in IronRDP's plain `String` config** (v0.2.0 Low, still open): the connector config takes the password as a `String`, which is not zeroised. | Low | accepted by the owner 2026-11-25. Remaining risk: the password may stay in freed memory after the session (same class as the accepted "secret residue" item) | - |
| 46 | Import | **mRemoteNG import keeps control characters; every path keeps bidi and format characters** (I3; with the known item "`settings.domain` not cleaned on import"). `mremoteng/file.rs` `read_node` cleans only the user name; `Name`, `Descr`, `Hostname` and the vault entry `Domain` keep DEL, C1 and (via character references) tab, LF, CR; `limits::clean` drops only category Cc, so U+202E and other Cf characters pass on all paths and can display a name or host reversed. No injection (text-only rendering, `validate_host` at connect). The tree setting `domain` is already checked by `is_valid_domain` on the JSON and backup paths; the mRemoteNG vault entry domain is not. | Low | fixed in M11 | 059d155, e98fc30 |
| 47 | Import | **`clear_pending` can skip while an inspect installs its result** (I4). `AppState::clear_pending` uses `try_lock` and only sets `page_reloaded` on `WouldBlock`; `install` stores the plan without looking at the flag, so a page load during an `import_inspect` can leave a decrypted backup in memory until the next pick, cancel or apply (auto-lock does not touch it). Inferred, rare. The M11 Task 10 fix covered the apply case only. | Low | fixed in M11 | ba089d2 |
| 48 | Sync / hub | **Unchecked `seq + 1`** (Y4). `prepare_push`, `attempt` and `reseed` add 1 without `checked_add` (release builds wrap, debug builds panic), and `HubStore::put` accepts any `seq`. Anyone with the hub secret can set `seq = u64::MAX` with a garbage body and "Re-seed" then computes 0 and is refused for ever; a peer's valid envelope at `u64::MAX` wedges every device's `last_seq`. | Low | fixed in M11 | 5ea88b8 |
| 49 | Sync / hub | **Hub `head.env` read uncapped** (known item). `read_head_unlocked` reads the head without a size cap (the config reader is bounded). | Low | fixed in M11 | 9da0a81, 37e2b2c |
| 50 | Sync | **Peer-controlled unbounded text in `snapshot_invalid` messages** (Y5). `Snapshot::from_plaintext` passes serde's message (which quotes the offending value) and `persist::sanitize` the node name into `SyncError::SnapshotInvalid`; `sync-errors.ts` has no wording for it, so the full text shows in Settings and the footer and is re-emitted with every `sync-status`. Text-only rendering, so a slow UI, not injection. | Low | fixed in M11 | 3f60454 |
| 51 | Sync | **Snapshot field lengths bounded only by the 64 MiB envelope** (threat-model weak cell). A peer can store very long names or hosts in the synced tree. | Low | accepted by the owner 2026-11-25. Remaining risk: a trusted peer (assumption 2) can bloat the tree up to the envelope cap; row 50 covers the error path | - |
| 52 | Sync / webview | **`sync_setup` is a persistent bulk exfiltration channel for a webview script** (Y6). A script (adversary 7) calls `sync_leave` and `sync_setup` with its own `https://` URL and CA; fernjo uploads the tree and `vault.fernjo` at once and pushes every later change there, and `sync_pairing_code` gives the script the sync key. Threat-model cell 7 names only URL-sized leaks. | Low | fixed in M11 (named in threat-model cell 7); a native confirmation showing the hub host for `sync_setup`/`sync_join` was not put to the owner and is the backlog item "Native confirmation for sync setup and join" | 8a9a566 |
| 53 | Sync | **Plain `http://` to loopback accepted in release builds** (Y7). `check_hub_url` allows it although the docs call it test-only; if the owner points fernjo at a loopback hub without the proxy, another local user can bind the port while the hub is down and receive the bearer hub secret. | Low | fixed in M11 (release builds refuse plain http; the sync end-to-end tests are debug-only and fail under `cargo test --release` by design) | 0275609, 7c27888 |
| 54 | Sync | **Quadratic sibling ordering on peer additions** (Y8). `Merger::order_siblings` does `position` plus `insert` per secondary node; 100 000 head-only nodes in a locally reordered folder cost about 10^10 steps per run on the sync thread (estimate, timing **unconfirmed**). | Low | fixed in M11 | e4ba3b0 |
| 55 | Sync | **`sync_pairing_code` works without an unlocked vault** (threat-model weak cell). | Low | accepted by the owner 2026-11-25. Remaining risk: anyone at the unlocked OS session, or a webview script, reads the hub secret and sync key without the master password; requiring an unlock would break pairing for groups without a vault | - |
| 56 | Sync | **The sync key is never rotated** (threat-model weak cell). | Low | accepted by the owner 2026-11-25 (backlog "Sync key rotation"). Remaining risk: a removed or lost device keeps the key and can decrypt heads it can fetch until the group is re-created (rotating the hub secret cuts its hub access) | - |
| 57 | Sync / hub | **Hub without request timeout or connection limit of its own** (threat-model weak cell). | Low | accepted by the owner 2026-11-25. Remaining risk: a hub exposed without the reverse proxy of `Docs/hub.md` can be held open by slow clients | - |
| 58 | Session manager / webview | **OSC 8 hyperlinks bypass `open_external_url`** (P2, W2). The `Terminal` options set no `linkHandler`, so xterm's `OscLinkProvider.defaultActivate` shows a native `confirm()` with server-chosen text and calls `window.open`; today only wry's default (no new-window handler) stops the popup, the URI is never checked by `check_external_url`, and legitimate OSC 8 links never work. Threat-model cell 1 ("a clicked link goes through `open_external_url`") does not hold for them. | Low | fixed in M11 | 4c481b6 |
| 59 | Session manager | **Closing a tab just as its connect finishes can leave an authenticated session with no UI** (P4). If `shut_down` finds `ops == None` and the connect task then runs `install_ops` and spawns `write_ops` in the same poll, `abort` stops `run` only at `forward`; `Shared.ops` holds the writer's own sender, so the writer never ends, keeps the live session, and the entry is gone from the map (not counted, not closed). Timing **unconfirmed**; same shape in `sessions/rdp.rs`. | Low | fixed in M11 | f9e974c |
| 60 | Session manager | **Quick connect accepts `user:password@host`** (P5). `validate_quick` refuses whitespace, controls and `@` in the user but not `:`; `ssh://admin:secret@srv` puts the password into the tab title, `open-tabs.json` (restored every start) and the server's auth log as a user name. | Low | fixed in M11 | a6a8cc6 |
| 61 | Session manager / UI | **The RDP clipboard marker is read separately from the session's real setting** (P6). `#loadMode` reads `node.rdpClipboard` via `get_node` with a `?? true` fallback that duplicates `DEFAULT_RDP_CLIPBOARD`, while the session resolves its own plan; a sync apply or edit between the two calls makes them disagree. Rust drops local offers when its clipboard is off, so only the marker can be wrong. | Low | fixed in M11 | a8e6c99 |
| 62 | Webview | **The capability grants much more than the UI uses** (W1). `core:default` includes `allow-emit` (a script can forge `vault-status` or `sync-status` to the page's own listeners, for example "Vault: locked" while unlocked), tray and menu creation that outlives a reload, and path resolution (OS account name). The UI needs only `invoke`, `Channel` and `listen`. Whether channels need no capability is **unconfirmed**. | Low | accepted for now by the owner 2026-11-25; narrowing `core:default` to `core:event:allow-listen` and `allow-unlisten` after a check in a real build is the backlog item "Narrow the webview capability". Remaining risk until then: a script can forge status events and create tray or menu items | - |
| 63 | Webview | **Revealed secrets sit in inputs without `autocomplete="off"` inside a submitted form, with WebView2 autofill on** (W3). `VaultManager.svelte` reveal inputs (`cred-revealed-password`, `cred-revealed-passphrase`) lack the attribute every other secret input has, and `generalAutofillEnabled` stays at its default. If Chromium saves the value on Save, the password lands unencrypted in the WebView2 profile, breaking "never written to webview storage". **Unconfirmed** (not tested against a real profile). | Low (Medium if the save is confirmed) | fixed in M11 (it is unconfirmed whether Chromium ever saved the revealed values; general autofill is now off) | 8ffbc75 |
| 64 | Webview | **CSP lacks the directives `default-src` does not cover; `freezePrototype` is off** (W4). Without `form-action 'none'` a script after an injection can POST a form to any host and only the nav guard (with the WebView2 blind-request residual) stands in the way; `base-uri`, `object-src` and `frame-ancestors` are similar zero-cost layers. | Low | fixed in M11 (CSP directives added); `freezePrototype` stays off and the CSP load in a release binary is unchecked: owner checks | 8ffbc75 |
| 65 | Webview / app | **`restart_app` skips the close confirmation and the sync close push** (W5). `AppHandle::restart` replaces the process without `CloseRequested` or `ExitRequested`; the UI's "Restart now" does not check for connected sessions, so they are cut without "Close fernjo?" and `push_before_close` does not run. | Low | fixed in M11 for the confirmation; no push by design: "Restart now" exists only while a data folder change waits, when sync is paused (`sync_runner::ready`), so the restart pushes nothing (corrected after the final review, I1) | 80a3538 |
| 66 | Webview / dev tooling | **The DevTools-port recipe exposes the full command set to every local account** (W6). `--remote-debugging-port` listens on loopback without authentication while the owner runs the documented recipe; a process of another OS account can `Runtime.evaluate` and call `clipboard_read_text`, or, on a non-scratch run, `reveal_credential` and `sync_pairing_code`. | Low | fixed in M11 | 8ffbc75 |
| 67 | Webview / app | **The clipboard time limit bounds the wait, not the number of stuck reader threads** (W7; the M11 Task 13 fix is incomplete in this respect). While a clipboard owner hangs, every paste leaves a blocked `spawn_blocking` thread; repeated pastes or a script fill tokio's blocking pool and then sync, import, export and the native dialogs queue behind them. | Low | fixed in M11 | 75968b1 |
| 68 | Webview / secrets boundary | **The no-secret guard reaches only `session_not_connected` for `rdp_input` and `rdp_clipboard`** (implementation finding, M11 Task 9): exercising their connected path needs a hook that injects a session manager into `AppState`. | Low | accepted by the owner 2026-11-25. Remaining risk: a secret in a connected-path error of these two commands would not be caught by `no_response_contains_a_secret` (both return fixed errors today) | - |
| 69 | Release | **`tools/check-workflows.sh` can be bypassed by ordinary YAML forms** (C2). Confirmed on fixtures (exit 0 each): a YAML comment after the block indicator of a `run:` block, a comment line inside a run block holding an expression (GitHub expands it, a newline breaks out), flow-style steps and quoted keys (also hiding an unpinned `uses:`), a multi-line quoted `run:` value; `workflow_run` and `github-script`'s `script:` are not checked at all. | Low | fixed in M11; "Require actions to be pinned to a full-length commit SHA": on (owner, 2026-11-25); CodeQL for `actions`: in `codeql.yml` | f884b08, fb50edc |
| 70 | Release | **The release checkout uses the tag name, and `actions/checkout` prefers a branch of that name** (C3; confirmed in the pinned `src/ref-helper.ts`). A branch named like the tag at release time (accident or write-access actor) gets built and attached. No rulesets exist. | Low | fixed in M11; tag ruleset for `v*`: on (owner, 2026-11-25) | 1329aea |
| 71 | Release | **Release integrity rests on mutable assets** (C4). The unsigned installers (accepted gap) can be checked only against `SHA256SUMS` in the same release, which `--clobber` can replace together with them; tags can be moved, immutable releases are off, and there is no build provenance. | Low | build provenance added in M11 (owner decided 2026-11-25: `actions/attest-build-provenance` in `publish`, `gh attestation verify` pinned to repo, signer workflow and source tag in the README; first exercised on the v0.3.0 release run, so unverified until then); the `v*` tag ruleset is on (owner, 2026-11-25); `release.yml` attaches to a draft and publishes it (M11); immutable releases: on (owner, 2026-11-25) | 4bf4185, 6643a6d, bf0013e |
| 72 | Release | **`publish` merges every `installers-*` artifact into one folder** (C5). With `merge-multiple: true` code running in one platform's build job could upload an extra artifact and overwrite another platform's installer before `SHA256SUMS` is computed; the technique is **unconfirmed** for this repository. | Low | fixed in M11 (an artifact overwritten under the same name by one build job is not detected; tied to row 71, provenance) | 1329aea |
| 73 | Release | **The pull-request dry run publishes fork-built installers as artifacts of the official repository** (C6). An approved fork PR touching the packaging paths produces downloadable installers for 7 days on the project's own run page, a ready lure. | Low | fixed in M11 (the recorded check needs a real fork PR run and is still open) | 1329aea |
| 74 | Release / repo | **The `.gitleaks.toml` UI allowlist exempts whole files and its regex never matches** (C7). With the default `condition = "OR"` and `regexTarget` = secret, the `paths` entry alone exempts every `generic-api-key` finding in `store.svelte.ts` and `store.test.ts` (confirmed with gitleaks v8.30.1 on a scratch repository). The M11 RDP key allowlist is narrow and needs no change. | Low | fixed in M11 | d50ed67, 65e9011 |
| 75 | Dev tooling | **`tools/ssh-test-server.sh` keeps state in a fixed `/tmp` folder and kills the PID it finds there** (C8). On a shared Linux machine with `/tmp` shared, another user can plant `agent.pid` and make `start` or `stop` kill one of the developer's processes (the throwaway keys do not leak). macOS and CI are not affected. | Low | accepted by the owner 2026-11-25. Remaining risk: developer-only script, not shipped; a hostile local user on a shared Linux box can kill one developer process and block the test server | - |
| 76 | Repository | **`.gitignore` does not cover the newer user-data files** (C9): `*.fjbk`, `.device/`, `sync.json`, `sync-base.json` (tree plus vault bytes), `open-tabs.json`, `vault-marks.json`, `known_hosts*`, `rdp_certs.confirmed`, hub `head.env`, `*.bak`. A scratch `FERNJO_DATA_DIR` inside the repository creates them; one mistaken `git add` publishes them. | Low | fixed in M11 | dfa6806 |
| 77 | Supply chain | **cargo-deny's `unmaintained` scope is left at the default, and 6 of 8 ignores read as "not encountered"** (C10). cargo-deny 0.22.0 reports newly unmaintained crates only when they are direct dependencies; RUSTSEC-2024-0370, 2026-0370, 2026-0371, 2026-0372, 2023-0089 and 2026-0441 still describe crates in `Cargo.lock`, and the CLAUDE.md rule would have them deleted. | Low | fixed in M11 | f25c7fb |
| 78 | App (macOS) | **Cmd+Q with no main window** (implementation item, M11 Task 13): the code already lets the exit go ahead when no main window exists (`exit_action` returns `Allow` without connected sessions). | - | not a defect (no change) | - |
| 79 | Webview / secrets guard | The RDP user/domain sentinel check in `no_response_contains_a_secret` was vacuous (`AppState` `Debug` prints no tree); replacing it with a check on a resolved RDP plan found a real leak: `RdpPlan`'s derived `Debug` printed user name and domain in clear. Found by the Task 9 review. | Low | fixed in M11 | 55928fa |
| 80 | Data at rest | `src-tauri/src/data_folder.rs` `copy_atomic`/`copy_data_files` (data-folder change) followed a symlink at the source name (copying a link target into a newly chosen, possibly synced folder) and used a fixed temp name `<name>.fernjo-copy.tmp` that followed a planted link. Found by the second read of #21. | Medium (same class as #21) | fixed in M11 | c91da1a |

### What the reviewers found sound

- Vault and data at rest (V): `fernjo-fs` temp names and `.bak` by rename, capped reads, `persist.rs` fallback and `move_aside`, the `Store` fingerprint check, vault format and crypto (Argon2id, XChaCha20-Poly1305, AAD binding, KDF bounds before derivation), vault lifecycle and rollback marks, the backup container, redacted `Debug`, keychain handling, vault commands and the idle-lock panic and poison guards.
- SSH (S): host key decision before any authentication with every failure path rejecting, trust written only after a verified handshake, `validate_host`, the `known_hosts` parser, the algorithm policy, authentication caps, agent source selection, timeouts, fixed error texts, redacted secrets and the session input queue in front of the session.
- RDP (R): the TLS verifier (strict handshake signature via rustls, no resumption, no key log), connect order with leftover X.224 bytes refused, standard RDP security off and NTLM only, the pin store, the channel cap against `ironrdp-svc` and the DVC parser, DVC decompression bounds, bulk compression off, framebuffer and desktop clamps, the clipboard caps, the app side and the UI clipboard gating.
- Import, export and backup (I): the mRemoteNG pre-scan, parser limits, PBKDF2 budget and crypto, mapper cost bounds, report caps, the connections format, the backup container, `sanitize_nodes`, `import_commands.rs` (paths only from native dialogs, plan-then-apply, lock order) and the export-target guard.
- Sync and hub (Y): the envelope, the HTTPS client (no redirects, no proxy, pinned CA, timeouts, bounded bodies), pairing, the keychain item, state files, head checks in `open_head`, tree and entry merges, `sync_port.rs` locking and compare-then-apply, `sync_commands.rs`, the runner, the vault sync functions other than `adopt_merged`, the hub (auth before body, caps, CAS, history) and its container deployment.
- Session manager and IPC (P): prompt types and the prompt hub, keyboard-interactive caps, phase guards, `InputBudget` and resize coalescing, flow control, `classify_end`, `connect_plan.rs`, `quick.rs`, `open_tabs.rs`, `clipboard.rs`, `session_commands.rs`, the RDP app side, the UI session store, shortcuts (no OSC 52, xterm window options off) and `TerminalView.svelte`.
- Webview and secrets boundary (W): `tauri.conf.json` (no global Tauri, no asset protocol, no remote IPC, CSP without `unsafe-eval`), plugin order, the nav guard, the ACL check for remote origins, page-load cleanup, `open_external_url`, no HTML sinks in `ui/src`, `localStorage` view state only, vault and sync command boundaries, the no-secret guard and its count guard, `open_tabs.rs` and the import and data-folder path handling.
- Release workflow and scripts (C): top-level `contents: read` with write only in `publish` and CodeQL, SHA-pinned actions, untrusted values only through `env:`, the publish job, cache scopes, build pins, `check-no-build-paths.sh` (the M11 Task 11 fix is correct), the smoke-test scripts, the notices generator, the performance scripts, `deny.toml` sources and licences, the bundle configuration, the required checks and the narrow M11 `.gitignore`/`.gitleaks.toml` additions.
- Diff `v0.2.0...HEAD` (D): the hub HTTP layer, store and deployment, the sync client, envelope, pairing, engine, state files and keychain item, the app sync commands and port (except row 30), vault adopt/replace/install/merge, `fernjo-fs` (except row 21), quick connect, open tabs, the session queue, pending host-key trust, Pageant selection, idle auto-lock, native paste, the RDP TLS verifier, channel cap and write timeout, the import changes, the AppImage menu entry, the data-folder guard, the webview side and the CI and dependency changes.

## v0.3.0 readiness

Date 2026-11-25. Branch `feature/m11-hardening-security`, pushed, with the draft pull request #48 to `dev`. The section was first written at code head `bf0013e` and updated after the fix wave of the final M11 review (I1, I2 and Minors 1 to 8 of `.superpowers/sdd/2026-11-24-milestone-11-hardening-security/final-review.md`); the command table below was run again at `73c820e`, and the commit that updates this section changes only documents, so the results hold for the final head. The CI results of PR #48 below are those of its head at the time of writing (`2e6f90d`, before the fix wave); the results of the final head go into this section when the pull request is final. Plan `Docs/superpowers/plans/2026-11-24-milestone-11-hardening-security.md`, Task 20. This section prepares the decision; no release step was performed (no version bump, no release branch, no tag). The version files still say `0.0.0`, so step 1 of the reusable checklist (`bash tools/check-release-version.sh v0.3.0`) is not run here; it belongs to the release branch.

### Reusable checklist on the branch head

- **Step 2, documentation matches the app:** `README.md` (RDP bullet: NLA required, clipboard default and mark; a sync bullet; the privacy statement now names the hub that sync talks to when it is set up; install section and attestation command unchanged), `SECURITY.md` (what matters most: NLA, sync, symlinks and memory; a "Releases" paragraph on attestations and the missing code signing) and `CHANGELOG.md` `[Unreleased]` (milestones M9, M10 and M11 named; the minimum weight of queued input added) were compared with the code and its error texts (`nla_required`, `certificate_unsupported`, `input_queue_full`, `quick_user_password`, `changed_on_disk` in `ui/src/lib/sync-errors.ts`, the update-limit text, "Clipboard shared with"). `ui/src/lib/shortcuts.ts` was not changed in M11, so the README shortcut table is as checked in M10. `CLAUDE.md` "Project-specific" records `fernjo-fs`, the channel cap, `tls::upgrade`, `resize_queued`, `MIN_OP_WEIGHT` (new sentence), NLA and the attestation permissions. `dotnet run tools/roadmap.cs -- check` is in the table below.
- **Step 3, build and test evidence:** the table below, plus `gh pr checks 48` at `2e6f90d`: `rust` (Linux, with the SSH container and every Unix-only test), `ui`, `tauri-build`, `cargo-deny`, `workflows`, `roadmap`, CodeQL `analyze (rust)` and `analyze (javascript-typescript)` and the `release.yml` dry run `build (linux|macos-arm64|macos-x64|windows)` pass (`publish` skipped, as on every pull request). The `CodeQL` summary check fails with 8 new alerts, all in test code (6 "hard-coded cryptographic value" in `src-tauri/src/idle_lock.rs` tests and `crates/fernjo-import/tests/memory.rs`, 2 "cleartext logging" in `crates/fernjo-import/tests/memory.rs` and `src-tauri/src/sessions/rdp/tests.rs`, where a sentinel password is asserted absent); they are open on the pull request and need the owner's dismissal as test code, as in M9. The fix wave's commits have not been through CI yet.
- **Step 4, security review:** the section "v0.3.0 security review" above (nine reviewers, rows 21 to 80, every row decided). `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length` on 2026-11-25: `0` (covers `dev` and `main`); the branch was scanned on PR #48 (see Step 3: 8 new alerts, all in test code). Open Dependabot alert: `glib` GHSA-wrw7-89jp-8q8g, known since M0 and accepted. gitleaks v8.30.1 over the history (`MSYS_NO_PATHCONV=1 docker run --rm -v "D:/VS-Code/fernjo:/repo:ro" ghcr.io/gitleaks/gitleaks:v8.30.1 detect --source /repo --config /repo/.gitleaks.toml --redact --no-banner`): 126 commits scanned, "no leaks found".
- **Step 5, known gaps:** the table below.
- **Step 7, verdict:** the last table of this section.

### Commands (Windows 11, `73c820e`, all run again after the final review's fix wave)

| Command | Result |
|---|---|
| `cargo build --workspace` | exit 0 |
| `cargo test --workspace` | exit 0, 1247 passed, 0 failed, 2 ignored (summed over 43 test binaries; `time_spent_on_the_host_key_prompt...` passed, no rerun needed) |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo deny check` | exit 0, "advisories ok, bans ok, licenses ok, sources ok" (61 duplicate-crate warnings only; no new ignore in M11) |
| `pnpm test` | exit 0, 59 files, 809 tests passed |
| `pnpm lint` | exit 0 (ESLint, Prettier clean, `svelte-check` 272 files, 0 errors, 0 warnings) |
| `pnpm audit --prod` | exit 0, "No known vulnerabilities found" |
| `bash tools/test-release-scripts.sh` | exit 0, 78/78 passed (one Unix permission case skips under Git Bash on Windows and says so) |
| `bash tools/check-workflows.sh` | exit 0 |
| `dotnet run tools/roadmap.cs -- check` | "Roadmap is valid and ROADMAP.md is up to date." |
| `cargo test -p fernjo-ssh` with the throwaway container (`eval "$(tools/ssh-test-server.sh start)"`, run, `tools/ssh-test-server.sh stop`) | exit 0, 95 passed, 0 failed; the container was removed afterwards; the agent test skips on Windows |

Not run here: the RDP tests that need a host (`cargo test -p fernjo-rdp --test connect` with `FERNJO_TEST_RDP_ADDR`, they skip without it, also in CI) and the Unix-only tests (file and folder modes, symlinks, FIFOs, `fernjo-hub` signal handling), which compile out on Windows. They ran on Linux in CI job `rust` of PR #48 at `2e6f90d` (pass); after the fix wave the `fernjo-fs` tests, the Unix ones included (the new `sweep_keeps_an_old_symlink_and_an_old_fifo_with_a_temp_name` among them), ran in `rust:1.100-alpine` through Docker here: 21 passed. The `fernjo-core` and `fernjo-vault` tests and clippy were checked for `x86_64-unknown-linux-gnu`, not run.

### Known gaps

| Gap | Disposition |
|---|---|
| **RDP on a real Windows 11 host after the M11 changes** (NLA required, own TLS verifier from PR #25, channel and update caps, clipboard marker): `cargo test -p fernjo-rdp --test connect` with `FERNJO_TEST_RDP_*` and one connection from `pnpm tauri dev` on a scratch `FERNJO_DATA_DIR` (certificate prompt, typing, resize, clipboard both ways, the marker). The NLA refusal is checked with a host whose security layer is set to "RDP" only (a host set to "SSL" still negotiates CredSSP and connects). The own TLS verifier has not met a real host either. | **Done** (owner report 2026-11-25: the tests against a real host, a connection from the app and the refusal with the security layer "RDP" all behaved as expected; recorded as reported, without test counts or host version) |
| **Sync on two real devices after the M11 sync fixes** (older-head refusal, vault file guard, `seq` checks, linear merge): pair, edit on each side, vault entry on one and connect with it on the other; the Linux laptop and its Secret Service keychain item were never run (M9 block "Open manual checks (owner): M9") | **Done** for two devices (owner report 2026-11-25, as expected; which devices was not recorded, so the Linux and Secret Service items of the M9 block stay open) |
| **Real-app UI checks of M11** (no WebView2 runtime on the development machine, so only the Chromium harness and unit tests ran): the paste filter with a hostile paste, an OSC 8 link from the SSH test container, the RDP clipboard hold (a hidden tab writes nothing), the "Restart fernjo?" dialog (no sync push before the restart: sync is paused while a data folder change waits), the CSP and `form-action` in a `pnpm tauri build --no-bundle` binary with no console warning, `freezePrototype` (left off), the opener plugin without its init script, the clipboard timeout with a hanging owner | **Done** for the paste filter, the OSC 8 link, the RDP clipboard hold, the restart dialog and the CSP in a release binary (owner report 2026-11-25, as expected). Not reported, still open and not blocking: `freezePrototype` (stays off), the opener plugin without its init script, the clipboard timeout with a hanging owner |
| **Windows sleep with an SSH tab open**: the SSH inactivity timeout was dropped because it cut healthy sessions after a sleep; the replacement (a bounded close, no detection) was never run through a real sleep | **Done** (owner report 2026-11-25, as expected) |
| **M10 owner checks** (roadmap, M10 block "Open manual checks (owner): M10"): quick connect, restore tabs, vault auto-lock, Pageant, Cmd+Q, native paste on all three systems, layout at 1280x800 | Owner checks, not run |
| **M7, M8 and earlier owner checks** (roadmap blocks "Open manual checks (owner)" and "Open manual checks (owner): M9"): Linux and macOS items postponed on 2026-11-15, the close dialog on every OS, the discoverability walk-through, M8 Windows Server with NLA | Owner checks, waived for earlier milestones, still open |
| **Unix-only tests** (`fernjo-fs` modes, symlinks and FIFOs, hub signals, the changed `agent.rs`): they ran on Linux in CI job `rust` of PR #48, last at its final head `136aa37` (pass) | Done for Linux (macOS: next row) |
| **`fernjo-fs` on macOS is untested by CI**: CI job `rust` runs on Linux only; the macOS jobs of `release.yml` build and smoke-test the installers but run no tests. The `O_NOFOLLOW` and `O_NONBLOCK` flags are the same libc flags on macOS, so the risk is low | Known gap; a macOS test job (even `cargo test -p fernjo-fs -p fernjo-core -p fernjo-vault`) would close it |
| **`release.yml` dry run** for the packaging inputs changed in M11 (provenance permissions, `publish` folders), and CodeQL on the branch | Passed on PR #48 at its final head `136aa37` on all four platforms; CodeQL passed after the owner had the 8 test-code alerts (#150 to #157) checked and dismissed as "used in tests" (2026-11-25); PR #48 merged into `dev` as `735dc25` |
| **Build provenance** (row 71) is first exercised on the v0.3.0 release run; `gh attestation verify` with `--repo`, `--signer-workflow` and `--source-ref` has not been run against a real attestation | Unverified claim, not shown as verified; check on the release run |
| **Repo settings** (updated 2026-11-25): SHA pinning (row 69) and the `v*` tag ruleset (row 70) are on, CodeQL for `actions` is in `codeql.yml` (row 69), and required reviews on `dev` (row 32) were replaced by the rule that only the owner merges Dependabot pull requests. Immutable releases (row 71) are on too (owner, 2026-11-25, after PR #50 put the draft-then-publish `release.yml` on `dev`). The draft flow's `publish` job first runs on the v0.3.0 release itself (the `v0.0.0` rehearsal is retired, Step 6). | Done; the draft flow is first exercised on the v0.3.0 release run |
| **Row 73** (fork pull request dry run publishes artifacts of the official repository): needs a real fork pull request run | After release |
| **Accepted findings** (`Docs/DECISIONS.md` "M11: owner decisions on the security review (2026-11-25)"): the rest of row 22 (a frozen SSH tab is not detected), Lows 35, 36, 37, 38, 40, 41, 42, 45, 51, 55, 56, 57, 62, 68 and 75; acknowledged design changes (rows 21, 24, 28, 53); the glib Dependabot alert; unsigned installers; the v0.2.0 Medium on the RDP clipboard default | Accepted by the owner, remaining risks recorded |
| **Behaviour change that can surprise**: an RDP host without NLA no longer connects (backlog "RDP: allow servers without NLA per connection"); named in the CHANGELOG | Accepted by the owner (row 27) |
| **Not put to the owner**: a native confirmation for `sync_setup` and `sync_join` (row 52, backlog) | After release unless the owner wants it first |
| **Performance not re-run** after M11 (the JSON readers now run two passes, the writer and reader moved into `fernjo-fs`); `tools/measure-performance.ps1 -Exe target/release/fernjo.exe -Runs 10` needs a release build and the WebView2 runtime | Owner or a machine with the runtime, before the release if possible |

### Verdict

| Area | Verdict |
|---|---|
| Security review | **Go.** No High is open (row 21, a High by ruling, is fixed and re-read), every Medium is fixed in the code (22 to 31 and 80) or its remaining risk is accepted by the owner (the rest of row 22), and every Low is fixed, not a defect (78) or accepted with the reason recorded. Row 32 is a Medium whose code part is fixed (the Dependabot cooldown, which takes effect after the merge to `dev`) and whose other half, required reviews on `dev`, was replaced on 2026-11-25 by the rule that only the owner merges Dependabot pull requests; the repo settings of rows 69 and 70 are on, and row 71's immutable releases are on. What the review cannot show was the owner's list above (real hosts, real devices, real app), reported as passed on 2026-11-25. |
| Installers | **Not built locally in M11.** The `release.yml` dry run of PR #48 built and smoke-tested all four platforms at its final head `136aa37` (pass); the release run is the remaining evidence; provenance is unverified until the release run. |
| Docs | **Go.** README, `SECURITY.md`, `CHANGELOG.md` `[Unreleased]` and `CLAUDE.md` match the code as far as read; the known gaps are named above. |
| Performance | **Not re-run.** No claim is made for 0.3.0 beyond `Docs/performance.md` (measured for 0.1.1). |
| Repo settings | **Go.** Every setting is on (above); the draft-then-publish flow is first exercised on the release run. |
| **Overall** | **Go from M11's side** (updated 2026-11-25). Until then this line read "no-go until the owner checks"; the owner reported the RDP, sync and real-app checks as passed on 2026-11-25, and M11 is closed (roadmap, `done`). Still named above, none of them a blocker: performance not re-run, the M10 and earlier owner checks, three real-app items not reported, row 73, `fernjo-fs` on macOS, and build provenance, which only the release run can show. The release itself waits for the owner's instruction (`CLAUDE.md` "Releases"). |

## v0.3.0 result

Date 2026-11-25. Branch `release/v0.3.0` from `dev` (`8bd25a0`, the merge of the last Dependabot pull request #49, which the owner had me handle for this release only); plan `Docs/superpowers/plans/2026-11-25-release-v0.3.0.md`, design `Docs/superpowers/specs/2026-11-25-release-v0.3.0-design.md`. The commands ran on the plan commit `59e2c05` plus the release edits (version bump with `Cargo.lock` (nine workspace crates, only their `version` lines changed), `CHANGELOG.md` `[0.3.0] - 2026-11-25`, README status line, roadmap release `0.3.0` done) on Windows 11.

| Command | Result |
|---|---|
| `bash tools/check-release-version.sh v0.3.0` | exit 0, "version 0.3.0 matches Cargo.toml and package.json" |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo test --workspace --locked` | exit 0, 1252 passed, 0 failed, 2 ignored (summed over 43 test binaries) |
| `pnpm install --frozen-lockfile` | exit 0 |
| `pnpm test` | exit 0, 59 files, 816 tests passed |
| `pnpm lint` | exit 0 (Prettier clean, `svelte-check` 272 files, 0 errors, 0 warnings) |
| `pnpm audit --prod` | exit 0, "No known vulnerabilities found" |
| `cargo deny check` | exit 0, "advisories ok, bans ok, licenses ok, sources ok" |
| `bash tools/check-workflows.sh` | exit 0 |
| `bash tools/test-release-scripts.sh` | exit 0, 79/79 passed |
| `dotnet run tools/roadmap.cs -- check` | "Roadmap is valid and ROADMAP.md is up to date." |

Not run here: the live SSH container tests (`cargo test -p fernjo-ssh`; they run in the CI `rust` job of the release PR; the M11 readiness run had 95 passed with the container), the RDP tests that need a host (skip without `FERNJO_TEST_RDP_ADDR`, also in CI) and the Unix-only tests (they run on Linux in CI). The first `cargo test` run of the gate overlapped with a second copy of the script and its log was mixed (1222 counted); the count above is from a clean run of the same command afterwards.

**Delta review since the security review** (`735dc25..HEAD`, the merge of PR #48): five commits, #49 (`@tauri-apps/api` 2.12.4 to 2.12.5 in `package.json` and `pnpm-lock.yaml`, two version and checksum lines each), #50 (`release.yml` draft-then-publish, `codeql.yml` adds the `actions` language, `tools/test-release-scripts.sh` one test, `CLAUDE.md`, README, `SECURITY.md`), #51 and #52 (documents) and the plan commit. `git diff --name-only` lists no file under `crates/`, `src-tauri/src/` or `ui/src/`, so the delta holds no application code and the `security-review` skill was not run. The `release.yml` diff was read: the tag push starts the run, `publish` first checks that the release is a draft, attaches installers and `SHA256SUMS` with `--clobber`, attests provenance and publishes last. No finding.

- `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length`: `0`. Open Dependabot alert: `glib` GHSA-wrw7-89jp-8q8g, accepted since M0.
- gitleaks v8.30.1 via Docker over the history: `no leaks found` (51 commits scanned).
- CI on `dev` at `8bd25a0`: `CI`, `CodeQL` and `Roadmap` completed with success.

**Known gaps** (carried over from "v0.3.0 readiness", brought up to date)

| Gap | Disposition |
|---|---|
| RDP on a real Windows 11 host after the M11 changes, sync on two real devices, real-app UI checks of M11, Windows sleep with an SSH tab | Done (owner report of 2026-11-25, see "v0.3.0 readiness"; steps not itemised) |
| Linux Secret Service keychain item and any Linux device in sync | Open, unverified (CHANGELOG says so) |
| M10 owner checks, M7 and M8 and earlier owner checks (roadmap blocks) | Owner checks, not run or waived, still open |
| `fernjo-fs` on macOS (CI tests on Linux only) | Known gap, low risk (same libc flags) |
| Performance not re-measured since v0.1.1 | Not re-run: no WebView2 runtime on this machine; CHANGELOG and README claim no number for 0.3.0 |
| Build provenance and the draft-then-publish flow | Verified on the release run of 2026-11-25 (see "Release" below): the draft was filled and published by `release.yml`, `gh attestation verify` passed on all five installers |
| Row 73 (fork pull request dry run publishes artifacts of the official repository) | After release |
| Accepted findings, acknowledged behaviour changes, the NLA requirement, row 52 not put to the owner | Accepted by the owner (`Docs/DECISIONS.md` "M11: owner decisions on the security review (2026-11-25)"), unchanged |

**Verdict**

| Area | Verdict | Reasoning |
|---|---|---|
| Security review | Go | No High or Medium open (see "v0.3.0 readiness"); the delta since it holds no application code; 0 open code-scanning alerts, gitleaks clean |
| Installers | Go on the dry run | Judged by the dry run of the release PR; the release run then built, smoke-tested, attested and published them (see "Release" below) |
| Docs | Go | README, CHANGELOG, SECURITY.md, roadmap and this file match the code and the evidence; unverified items are named as such |
| Performance | Not re-run | No claim is made for v0.3.0 |
| Repo settings | Go | All settings on (SHA pinning, `v*` tag ruleset, immutable releases, CodeQL for `actions`); the draft-then-publish flow first runs on this release |

**Overall: no unfixed High or Medium finding; no blocker for v0.3.0 from the checks run here. The PR to `main` and the tag wait for the owner's instruction.**

**Release (2026-11-25, on the owner's instructions: go for the PR after the report, go for the tag and the back-merge at Stop B).**

- Release PR [#53](https://github.com/benjo-code/fernjo/pull/53) (`release/v0.3.0`, head `361b1db`) merged into `main` with a merge commit, `8a450b0` (parents `0cf988f` and `361b1db`). All checks passed: `roadmap`, `rust` (steps "Start the SSH test server" and "Run cargo test --workspace" succeeded, so the SSH container tests ran in CI), `ui`, `tauri-build`, `cargo-deny`, `workflows`, CodeQL `analyze` for `actions`, `javascript-typescript` and `rust` and the `CodeQL` result (no new alerts, nothing dismissed). The release dry run [45688207067](https://github.com/benjo-code/fernjo/actions/runs/45688207067): "Check the binary for build paths" and the installer smoke test `success` on `build (windows)`, `build (macos-arm64)`, `build (macos-x64)` and `build (linux)`; `publish` skipped by design. `CI`, `CodeQL` and `Roadmap` then passed on `8a450b0` on `main`.
- Tag `v0.3.0` on `8a450b0` (pushed with `git tag v0.3.0 origin/main`; `git ls-remote` shows the same hash), then the draft release at once with `gh release create v0.3.0 --draft --verify-tag`. The release notes are short and hand-written in the style of v0.1.1 (the CHANGELOG stays the detailed list and is linked). `release.yml` run [45693223198](https://github.com/benjo-code/fernjo/actions/runs/45693223198): `build (windows)`, `build (linux)`, `build (macos-x64)`, `build (macos-arm64)` and `publish` all `success`. This was the first run of the draft-then-publish flow: the check for a draft, the attestation, the upload and the publish step all worked without a rerun. The release [v0.3.0](https://github.com/benjo-code/fernjo/releases/tag/v0.3.0) is not a draft and not a prerelease; `gh release view` shows `targetCommitish: dev` (the draft's default target; the tag itself is on `8a450b0`).
- Assets: `fernjo_0.3.0_x64-setup.exe`, `fernjo_0.3.0_aarch64.dmg`, `fernjo_0.3.0_x64.dmg`, `fernjo_0.3.0_amd64.deb`, `fernjo_0.3.0_amd64.AppImage` and `SHA256SUMS`. Downloaded into an empty folder: `sha256sum -c SHA256SUMS` reported `OK` for all five; `bash tools/verify-installers.sh 0.3.0 <dir>` exits 0 on a folder that holds only the five installers.
- Provenance: `gh attestation verify <file> --repo benjo-code/fernjo --signer-workflow benjo-code/fernjo/.github/workflows/release.yml --source-ref refs/tags/v0.3.0` exited 0 on all five installers; the JSON output shows signer `release.yml@refs/tags/v0.3.0`, source ref `refs/tags/v0.3.0` and source digest `8a450b0`. The same command with `--source-ref refs/tags/v9.9.9` exits 1. `gh` 2.105.0 prints nothing on success when its output is not a terminal; the exit code and `--format json` carry the result. This was the first attestation check against a real one.
- Back-merge PR [#54](https://github.com/benjo-code/fernjo/pull/54) (`main` into `dev`) merged with a merge commit, `6c757ef`; `origin/main` is an ancestor of `origin/dev`, which holds version `0.3.0`. All its checks passed.

Still unverified after the release: an installer started on a real machine (the smoke tests prove that it starts on the runner), sync on Linux and the Linux Secret Service keychain item, `fernjo-fs` on macOS, performance for 0.3.0, the M10 and earlier owner checks, and row 73 (the other known gaps are in the table above).

## M13 automatic updates (evidence and open checks)

Evidence recorded 2026-11-26 on branch `feature/m13-auto-update` (Windows 11 host). Windows blocks freshly built native binaries on this machine (application control), so the Rust commands ran in a Linux container (Ubuntu 22.04 with the WebKitGTK build dependencies, the repository mounted, `cargo` 1.100.0); `pnpm`, `node`, `bash tools/...` and `dotnet` ran natively. Windows-only code is compiled by CI only.

### Commands

| Command | Result |
|---|---|
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo clippy -p fernjo-app --lib --bins -- -D warnings` (the shipped, feature-off configuration; now also a CI step) | exit 0 |
| `cargo test --workspace` | exit 0; 1350 passed, 0 failed, 2 ignored over 76 result lines (fernjo-app lib 437, `tauri_conf` 15, `updater_feed` 21); the SSH integration tests skip without the throwaway container |
| `pnpm test` | 64 files, 848 tests passed |
| `pnpm lint` | 281 files, 0 errors, 0 warnings (eslint, prettier, svelte-check) |
| `cargo deny check` (cargo-deny installed in a one-off container, not part of the dev image) | `advisories ok, bans ok, licenses ok, sources ok` |
| `bash tools/check-workflows.sh` | exit 0 |
| `bash tools/test-release-scripts.sh` | 152/152 passed |
| `dotnet run tools/roadmap.cs -- check` | see the roadmap evidence of M13 |

Re-run on 2026-11-27 after the final review fixes, same setup: `cargo fmt --all --check` and both clippy commands exit 0; `cargo test --workspace` 1359 passed, 0 failed, 2 ignored (fernjo-app lib 444, `tauri_conf` 17, `updater_feed` 21; the SSH integration tests skip without the throwaway container); `cargo test -p fernjo-core --example verify_update_signature` 9 passed (an example, so the workspace run does not include it); `pnpm test` 64 files, 855 tests passed; `pnpm lint` 0 errors and 0 warnings; `bash tools/check-workflows.sh` exit 0; `bash tools/test-release-scripts.sh` 157/157 passed (the `chmod 000` check is skipped on Windows); `gitleaks detect` over the history no leaks. `cargo deny check` was not repeated: no manifest, lock file or deny list changed since the run above.

### What the tests pin

- Fake feed (`src-tauri/tests/updater_feed.rs`, 21 tests): newer version offered, same, older, pre-release and skipped version not offered; missing, wrong-key and tampered signatures and a signed-version mismatch refused; unreachable feed changes nothing (`feed_unreachable`), 404 and broken body told apart; oversize declared length, a stream past the cap and a stalled download cut off; `check_sends_exactly_one_get_to_the_pinned_path` (one `GET /latest.json`, no query, no cookie, no authorization) and `redirect_hops_are_counted_and_followed`.
- Configuration (`src-tauri/tests/tauri_conf.rs`): `updater_config_is_pinned`, `update_test_hooks_are_not_a_default_feature`, `capability_lists_exactly_the_pinned_permissions`, `capability_has_no_core_default_and_no_updater_permission`.
- Guards: `command_table_covers_every_tauri_command` and `no_response_contains_a_secret` cover the six update commands; `a_returning_install_clears_sync_closing_so_the_window_closes_and_a_retry_runs` pins the install order fix.
- UI: `ui_imports_only_the_tauri_modules_the_capability_covers` and `no_html_injection_in_ui` (`ui/src/lib/update.test.ts`).
- Release scripts: `latest.json` shape, signatures, URLs and the file lists in `tools/test-release-scripts.sh`; the workflow pins (only `sign` names the secrets, only `environment: release-signing`, tag-only jobs) there too.

### Open owner checks (not run, not shown as verified)

1. GitHub: create the Environment `release-signing` with a required reviewer and the deployment tag policy `v*` **before the first tag**, then add the secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` to it (GitHub creates a missing environment without protection). Verify: `gh api repos/benjo-code/fernjo/environments/release-signing` shows the protection rule and the tag policy. **Done 2026-11-27:** that call shows a required reviewer (self-review allowed) and a deployment policy for the tag pattern `v*`; `gh secret list --env release-signing` names both secrets and the repository has none of its own. Administrators can still bypass the rules (`can_admins_bypass`).
2. The pull request dry run of `release.yml` (build jobs green, `sign`, `verify-signatures` and `publish` skipped, the macOS `.app.tar.gz` step and the collect step succeed); the run id goes into the roadmap evidence. **Done 2026-11-27:** run 46006685505 on pull request 62.
3. The first signed release run (v0.4.0): `sign` accepts key and password, `verify-signatures` passes, `latest.json` is attached to the draft (`gh release view vX.Y.Z --json assets`). Nothing proves signing before then. **Done 2026-11-28:** release run 46126735152, see "v0.4.0 result", "Release".
4. Real-app capability check in a `pnpm tauri build --no-bundle` binary with a scratch `FERNJO_DATA_DIR` and the DevTools-port recipe in `CLAUDE.md`: tree loads, an SSH session from `tools/ssh-test-server.sh` opens and terminal data arrives, `sync-status` and `update-status` events arrive, remote desktop full screen toggles. **Done 2026-11-27 (owner, Windows):** by hand with the installer of dry run 46013300816 and a scratch `FERNJO_DATA_DIR` instead of the DevTools-port recipe: tree, SSH session with `seq 1 200000`, `vault-status` after the idle auto-lock and remote desktop full screen worked as expected. `sync-status` and `update-status` were not observed themselves (same permission as `vault-status`); macOS and Linux not run.
5. **Deferred (owner, 2026-11-27) to the release after v0.4.0, with the real feed; part of that release's acceptance in the roadmap.** An update through the window on Windows, macOS and a Linux AppImage (optional earlier check against a local test feed: steps in "Update check against a local test feed" below; the HTTP feed is accepted because the merge file `tools/update-test.conf.json` sets `dangerousInsecureTransportProtocol`, not because of the cargo feature `update-test-hooks`): the app closes, the new version starts, `connections.json`, the vault and `settings.json` are untouched, Windows asks for no administrator rights, no SmartScreen or Gatekeeper warning for the updated app. **With a local feed passed on 2026-11-30** ("v0.5.0 update run"); the real feed stays with the release acceptance.
6. **Deferred like check 5.** A `.deb` install and a read-only AppImage location offer the release page and install nothing.
7. **Deferred like check 5** (the window needs an offered version). Visual look of the update window, progress bar and sidebar marker in the real app (WebView2, WebKit) at 1280x800, light and dark. **Passed 2026-11-30** ("v0.5.0 update run", owner report, no screenshots).

### Update check against a local test feed (optional, for owner check 5)

`tools/update-test.conf.json` is merged into the configuration of two local debug builds. It points the updater at `http://127.0.0.1:8765/latest.json` (8765 is a placeholder port: change it in that file and in the steps below together), pins the published TEST key of `src-tauri/tests/fixtures/update-test-key/` and sets `dangerousInsecureTransportProtocol`; `requireSignedVersion` stays on. No release uses it (`update_test_config_is_never_used_by_a_release` in `src-tauri/tests/tauri_conf.rs`).

Before you start:

- Such a build accepts any update signed with a key whose private half is public. Never hand it to anyone, and remove it afterwards.
- It has the identifier and the data folder of the real fernjo. Close the installed app, back up the data folder (`<OS config dir>/fernjo`, `%APPDATA%\fernjo` on Windows, or the folder chosen in Settings) and note the SHA-256 of `connections.json`, `vault.fernjo` and `settings.json`. On Windows the test build replaces the installed fernjo. Do not rely on `FERNJO_DATA_DIR` here: it switches the automatic check off, and the restarted app may not inherit it.

Run the commands from the repository root (Git Bash on Windows). `<feed>` is an empty folder outside the repository, given as an absolute path; `<NEW>` is the version in the root `Cargo.toml`.

| OS | `<bundle>` | Built below `target/debug/bundle/` | Platform key |
|---|---|---|---|
| Windows | `nsis` | `nsis/fernjo_<version>_x64-setup.exe` | `windows-x86_64` |
| Linux | `appimage` | `appimage/fernjo_<version>_amd64.AppImage` | `linux-x86_64` |
| macOS | `app` | `macos/fernjo.app` | `darwin-aarch64` or `darwin-x86_64` |

1. **Old version.** Set `version` under `[workspace.package]` in the root `Cargo.toml` to `0.0.1`, run `pnpm tauri build --debug --config tools/update-test.conf.json --bundles <bundle>`, move the result to a third folder, outside the repository and not `<feed>` (the next build overwrites `fernjo.app`), then `git checkout -- Cargo.toml Cargo.lock`.
2. **New version.** Run the same build command without the edit and put the update file into `<feed>`: the setup or the AppImage as it is; on macOS `COPYFILE_DISABLE=1 tar -C target/debug/bundle/macos -czf <feed>/fernjo_<NEW>_<aarch64 or x64>.app.tar.gz fernjo.app`.
3. **Sign** it with the test key (empty password):

       env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
         pnpm tauri signer sign -f src-tauri/tests/fixtures/update-test-key/test-only.privkey -p "" \
         --app-version <NEW> <feed>/<file>

4. **Feed.** Write `<feed>/latest.json` by hand (`tools/write-latest-json.mjs` is for releases only: it needs all four files and writes the release URLs, and it has no override on purpose):

       {
         "version": "<NEW>",
         "notes": "Update test",
         "platforms": {
           "<platform key>": {
             "signature": "<the whole content of <file>.sig>",
             "url": "http://127.0.0.1:8765/<file>"
           }
         }
       }

5. **Serve** the folder, on this machine only (run inside `<feed>`, stop with Ctrl+C):

       node -e 'const http=require("http"),fs=require("fs"),path=require("path");http.createServer((q,s)=>{console.log(q.method,q.url);fs.readFile(path.basename(q.url.split("?")[0]),(e,d)=>{if(e){s.writeHead(404);return s.end()}s.writeHead(200,{"Content-Length":d.length});s.end(d)})}).listen(8765,"127.0.0.1")'

6. **Update.** Install or start the old build (Windows: run its setup; Linux: `chmod +x` and start the AppImage from a writable folder; macOS: start `fernjo.app` from a writable folder). Settings, "Updates" shows 0.0.1. Use "Check now" (or wait a minute), then "Update and restart". Expected: the server logs one request for `latest.json` per check and one for the update file; the app closes; the new version starts and Settings shows `<NEW>`; the three hashes are unchanged (change no setting during the run); Windows asks for no administrator rights; no SmartScreen or Gatekeeper warning for the updated app. To see the confirmation, repeat from the old build with a session connected: "Install update?" appears, and "Keep open" leaves the download ready.
7. **Clean up.** Stop the server, uninstall or delete every test build, install the released version again, check that `git status` shows no change to `Cargo.toml` and `Cargo.lock`, and delete `<feed>`.

### Known residual limits

The feed body is read without a size cap by the plugin (bounded by the 15 s check timeout and the pinned HTTPS endpoint); the download cap overshoots by one read slice; `sign` trusts the output of `build` including its caches (existing pipeline behaviour); a macOS or Linux install that returns instead of exiting and a confirm that arrives after the state left Ready (for example because a check found a newer version while the dialog was open) are rare races; a quit on macOS through the menu (Cmd+Q) is likely held back by neither the close confirmation nor a running install (read in the dependency sources, roadmap backlog); all noted in `Docs/DECISIONS.md`.

## v0.4.0 attack on the update path

Run 2026-11-27 on `feature/m14-security-gate-v0.4.0`, headless: the real updater plugin in a Tauri mock app against a local fake feed signed with the published test key (`src-tauri/tests/updater_feed.rs`, 24 tests), the update state machine over a fake backend (`src-tauri/src/updater/tests.rs`, in the 49 tests of `--lib updater`) and the UI tests (`pnpm test`, 855 passed). Rust ran in the Linux build container; CI also runs them on Windows (job `rust (windows)`, run 46036986618: the four new tests passed there). No product code changed for this section.

| Scenario | Test | Result | Proof that the test can fail |
|---|---|---|---|
| Feed announces the same or a lower version | `same_and_older_version_are_not_offered` | nothing offered | M13 test |
| Signature made with another key | `wrong_key_signature_is_refused` | `signature_invalid` | M13 test |
| Modified file behind a valid `latest.json` | `tampered_download_is_refused` | `signature_invalid` | failed with the plugin's verification switched off |
| Feed and file redirected to another host | `redirect_to_another_host_accepts_only_signed_bytes` (new) | the genuine file is accepted from the other host, a modified one is refused | failed with the plugin's verification switched off |
| Download cut short, the server calling it complete | `truncated_download_is_refused` (new) | `signature_invalid` | failed with the plugin's verification switched off |
| Connection closed before the announced length | `truncated_download_is_refused` (new) | `download_refused` | the HTTP client's length check; there is no protection of our own to remove |
| Older signed file announced as a newer version | `signed_version_must_match_the_announced_one` | `signature_invalid` | M13 test |
| Genuine signature that names no version | `signature_without_a_version_is_refused` (new) | `signature_invalid` | failed with `requireSignedVersion` off |
| Release notes with markup | `notes_keep_markup_as_literal_text`, `notes_with_markup_render_as_text`, `no_html_injection_in_ui` | shown as text | M13 tests |
| A refused download (bad signature, too large, failed, stalled) with a session connected | `a_refused_download_leaves_nothing_to_install` (new) | state `failed`, no held bytes, no dialog, no ended session, no install | failed when the refused download was kept as `ready` with bytes |

The three removals were temporary: a copy of `tauri-plugin-updater` 2.14.1 whose `verify_signature` returns early, patched in through `[patch.crates-io]`; `requireSignedVersion: false` in the test's app; and a changed error arm of `run_install`. All were undone, after which `updater_feed` (24) and `--lib updater` (49) passed again and `Cargo.toml` and `Cargo.lock` were byte-identical to before.

Not covered: the platform's install handover (NSIS setup, bundle and AppImage replacement), GitHub's real redirects and release files, and the real window.

## v0.4.0 security review

### Checks (2026-11-27, at `ab43bb8`)

| Check | Where | Result |
|---|---|---|
| `/security-review` over `v0.3.1..HEAD` (run by a fresh agent; `origin/HEAD` is `origin/main` = `v0.3.1`, and `git diff --name-only origin/HEAD...HEAD` lists the same 82 files as `v0.3.1..HEAD`) | dev machine | no High or Medium finding at the skill's reporting threshold (8 of 10); 16 candidates examined and rejected |
| `cargo deny check` (cargo-deny 0.22.0) | dev machine, native | `advisories ok, bans ok, licenses ok, sources ok`; no new ignore |
| `pnpm audit --prod` | dev machine | no known vulnerabilities |
| `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open"`, and for `ref=refs/pull/65/merge` | GitHub | 0 and 0 |
| CodeQL on pull request 65 (`actions`, `javascript-typescript`, `rust`) | CI | passed, 0 results each |
| `gh api "repos/benjo-code/fernjo/dependabot/alerts?state=open"` | GitHub | 1: `glib` GHSA-wrw7-89jp-8q8g (medium), accepted since M0 |
| `bash tools/check-workflows.sh` | dev machine | exit 0 |
| gitleaks 8.30.1 `detect` with `.gitleaks.toml` | container | 68 commits scanned, no leaks (finding R2-P3 of the pipeline review is about what this rule set cannot see) |
| `command_table_covers_every_tauri_command`, `no_response_contains_a_secret` | container | both pass; `update_status`, `update_skip` and `set_check_for_updates` are in `table()`, `update_check`, `update_install` and `update_open_release_page` in `APP_HANDLE_EXEMPT` with a reason |
| Secrets in update data, by reading `updater.rs`, `updater/`, `app_settings.rs` and searching them and the update UI for logging and web storage calls | dev machine | nothing secret reaches them: the status event carries versions, cleaned notes, progress and fixed error codes; `settings.json` gains `checkForUpdates` and `skippedUpdateVersion`; no log, `console` or web storage call |

### Findings

Four independent reviewers (fresh, read-only, each with only its own brief: the M14 threat model, its files and questions, the severity scale and the known items) read `v0.3.1..HEAD` at `ab43bb8`: **U** updater (0 High, 2 Medium, 4 Low), **R** release pipeline and key handling (1 High, 4 Low), **W** webview surface (5 Low), **P** settings and privacy (5 Low). `/security-review` reported nothing. **K** marks a known item that went to triage. Severity scale: High = secret disclosure, code execution, signature bypass or data loss reachable by an adversary of the threat model; Medium = denial of service or integrity loss needing an unusual position, or a missing defence layer; Low = hardening, or needs local write access or a user mistake. Each finding was checked against the source before the ruling; 81 was reproduced again with a dummy value. Decisions: `fix`, or `owner` (acceptance proposed with the remaining risk; nothing is accepted before the owner answers).

| # | area | finding | severity (reviewer → ruling) | decision | fixed in |
|---|------|---------|----------|----------|----------|
| 81 | Release pipeline | **A direct npm dependency can capture the signing key** (R1). `sign` runs `pnpm tauri signer sign`; pnpm puts `node_modules/.bin` first on `PATH`, so a direct dependency that declares a `node` or `sh` program runs in the one step that holds the key, despite `--ignore-scripts` (and `pretauri`/`posttauri` scripts would run there too). No such program is in today's dependencies, and the job has never run. | High → High | fix | `2b81ca3`, `abddb30`; `release_signing_step_is_exactly_the_reviewed_one` (fails on six broken variants). Second read: holds; the first pin was too loose (tightened), key generation noted in `Docs/DECISIONS.md` |
| 82 | Updater (Windows) | **A failed install leaves fernjo running, invisible** (U1, W1). The plugin's `on_before_exit` hook hides every window and drops the single-instance lock before the setup is started; if the start fails (antivirus, application control) the app stays up with no window, and the next start is a second instance on the same data. | Medium and Low → Medium | fix | `cec69d4`, `da81792`; `the_plugin_exit_hook_is_replaced_so_a_failed_setup_start_keeps_the_app_usable` (a source pin). Second read: holds; stale tabs are row 84, pin tightened. Behaviour on Windows: owner check |
| 83 | Updater | **A large feed costs about 192 bytes of memory per byte** (U2, worse than K1): 32 MiB took 6 GB and stayed allocated while the update was on offer; the 15 s timeout cannot interrupt the parse. Needs control of the feed or a trusted TLS root. | Medium → Medium | fix | `01de9e9`, `a2af4c9`; `an_oversized_feed_is_feed_invalid_and_offers_nothing`, `an_endless_feed_is_cut_off_at_the_cap`, `the_configured_endpoint_is_what_a_release_build_asks`; against real GitHub over HTTPS: Linux (container) and Windows (CI run 46047410980); macOS: owner check. Second read: holds; untested endpoint and unchecked script limit fixed |
| 84 | Updater, UI | **After an install that installs nothing the tabs still look connected** (U3, W2, K5): the sessions are ended silently before the outcome is known; typing is swallowed and Reconnect fails. A confirmation that arrives late ends the sessions for nothing. | Low → Low | fix | `115cfd4`; `a_confirmation_that_no_longer_applies_ends_nothing`, `a_check_that_ends_after_the_confirmation_keeps_the_committed_download`, `after_a_failed_install_the_tabs_come_back_disconnected_and_nothing_is_saved`, `a_failed_install_tells_the_app_that_its_sessions_ended`. In the real app: owner check |
| 85 | Updater | **A signature switched to minisign's legacy mode is accepted** (U4): the 64-byte hash of a signed file then passes verification. The attacker does not choose those bytes, so the format checks fail the install. | Low → Low | fix | `8a467a2`; `a_signature_switched_to_legacy_mode_is_refused`, `rejects_a_signature_switched_to_legacy_mode` |
| 86 | Updater | **The signature names no platform** (U5): a feed that lists the Apple Silicon bundle for Intel Macs installs an app that cannot start. Needs control of the feed. | Low → Low | owner: binding the file name would make the installer names part of the update contract, so a later rename would stop every installed copy from updating | accepted by the owner 2026-11-27 |
| 87 | Updater | **"Install update?" opens by itself when the download ends, with "Install" as the default button** (U6, W3): an Enter meant for a shell ends all sessions. | Low → Low | fix | `e1a35f9`; `install_with_connected_sessions_waits_for_confirmation_then_closes_sessions_first`, `downloading_shows_progress_and_stage`. Changes the M13 flow: with sessions connected, a second click ("Restart to update") |
| 88 | Updater, UI | **"Check now" during a silent automatic check leaves "Checking…" on screen** (W4): no event follows when the check changes nothing. | Low → Low | fix | `6796ecb`; `check_now_during_an_automatic_check_runs_after_it_and_reports`, `a_status_read_during_an_automatic_check_hears_how_it_ended`. The final review found the same gap on "Update and restart": `3c5d5fb`, `an_install_click_during_an_automatic_check_hears_how_it_ended` |
| 89 | Updater | **"Every 24 hours" does not count sleep on macOS and Linux** (P2; recorded as a limit in M13): checks can be days apart on a laptop. | Low → Low | fix | `7703af5`; `a_day_asleep_counts_towards_the_next_check` |
| 90 | Settings | **A failed second read of `settings.json` at start turns checks back on** (P3, third case). | Low → Low | fix | `00c7444`; `a_settings_file_that_fails_only_at_the_second_read_stops_automatic_checks` |
| 91 | Settings | **The update opt-out can be lost** (P3, first two cases): a damaged `settings.json` falls back to its backup, which may still have checks on; going back to v0.3.1 and saving drops the setting. | Low → Low | owner: this is how every setting behaves; the switch can be set again | accepted by the owner 2026-11-27 |
| 92 | Updater (Linux) | **A `.deb` or self-built binary that inherits `APPIMAGE` offers a self-update** (P5): it can fail every time, or replace another program's AppImage. | Low → Low | fix | `b4d2056`; `install_kind_table`. A real AppImage still updating itself: owner check |
| 93 | Webview tests | **The capability guard tests miss TOML files, subfolders and inline capabilities** (W5). The shipped configuration is correct. | Low → Low | fix | `eb13690`; the tests of `tauri_conf.rs` fail on a TOML capability, a subfolder, an inline capability and a multi-line `default` feature |
| 94 | Documentation | **The privacy statement says less than the app does** (P1): a check is a chain of requests to two GitHub hosts with the usual headers, the operating system may contact a certificate authority, the WebView2 measurement predates the updater, and "the same release" is not enforced. | Low → Low | fix | `238242a`, `3f9b53f`; checked against the redirect chain of a real release URL (github.com, then release-assets.githubusercontent.com) |
| 95 | Documentation | **The release note does not say that checks are on by default** (P4). | Low → Low | fix | `c6d2c48`; read against the defaults |
| 96 | Release pipeline | **Release builds restore build caches** (K3, with R's detail): code run by CI on `dev` can leave something in a cache that a later tag build compiles into the signed files. | known → Low | fix: no restored cache on tag builds | `7caa948`; `release_builds_restore_no_cache_on_a_tag`. First run without cache on the v0.4.0 tag (2026-11-28, run 46126735152) |
| 97 | Release pipeline | **`sign` signs whatever `build` produced** (K3, the rest): a hostile build dependency ends up signed. | known → Low | owner: inherent in signing after building; pinned lock files, `cargo deny` and reviewed updates stand in front | accepted by the owner 2026-11-27 |
| 98 | Release pipeline | **`publish` does not check that it attaches what was signed, nor what else the draft holds** (R2): a swapped unsigned installer (`.dmg`, `.deb`) or a stray draft file would become immutable. Needs code running in the release run. | Low → Low | owner: new steps in jobs that have never run could cost the v0.4.0 version number; proposed for after v0.4.0 | accepted by the owner 2026-11-27 for v0.4.0; fix on the backlog |
| 99 | Repository | **The secret scan does not see a committed update signing key** (R3; reproduced with the test key). | Low → Low | fix | `63a5006`; gitleaks 8.30.1: five forms of the test key missed before, all found after; history still clean |
| 100 | Repository settings | **`rust (windows)` is not a required check** on `dev` or `main` (R4). | Low → Low | owner (GitHub setting) | required on `dev` since 2026-11-27 (set by the owner, read back) and on `main` since 2026-11-28 (set on the owner's yes, read back) |
| 101 | Documentation | **The fork rule of M11 row 73 holds only for forks that leave the workflow alone** (R5, K8): what stands in the way is the approval setting for fork runs. | Low → Low | fix (record it) | `cc7a190`; recorded in `Docs/DECISIONS.md` |
| 102 | Repository settings | **No creation rule for `v*` tags** (K11): anyone with write access (today one person) can push a release tag; the key stays behind the environment's reviewer. | known → Low | owner (GitHub setting) | accepted by the owner 2026-11-27 |
| 103 | Updater | **The download cap overshoots by a read slice** (K2; confirmed not worse). | known → Low | owner: bounded; changing it means changing the plugin | accepted by the owner 2026-11-27 |
| 104 | Updater (macOS, Linux) | **The install returns and the app restarts itself** (K4): rare races around that return; the review found no further defect. | known → Low | owner | accepted by the owner 2026-11-27 |
| 105 | Updater (macOS) | **Cmd+Q and the menu's Quit are held back by neither the close confirmation nor a running install** (K6; confirmed by check B on v0.3.1). | known → Low | fix; the rest (Quit from the Dock, log out, shutdown) accepted by the owner 2026-11-27 | `be54b68`; `the_quit_item_asks_the_main_window_to_close`, `another_menu_item_closes_nothing`, `the_mac_menu_quits_through_fernjos_own_item` (seen failing first). Re-check on a Mac passed (owner, 2026-11-27) |
| 106 | Updater | **A withheld or stale feed is not detected, and a trickling download has no overall time limit and no cancel** (threat model, U). A restart ends it. | Low → Low | owner | accepted by the owner 2026-11-27 |
| 107 | Updater (Linux) | **The AppImage replacement is not atomic** (U, in the plugin): power loss in between leaves it missing, with the old one in a temporary folder. | Low → Low | owner: plugin behaviour; reinstall by hand | accepted by the owner 2026-11-27 |
| 108 | Updater | **With nothing connected the install starts as soon as the download ends** (W, outside its area): an import, a sign-in prompt or an unsaved form is cut off. This is the one-click design of M13. | Low → Low | owner | accepted by the owner 2026-11-27 |

Known items with an earlier disposition were not rated again: K7 (administrators can bypass the environment), K9 (unsigned installers), K10 (`glib` alert).

Noted by the reviewers, not counted as findings: signed files are downloadable as run artifacts as soon as `sign` ends, so the version number of a rejected release must not be used again; the hub image is pushed without waiting for the signing approval; the update feed is whatever GitHub calls "latest" (a hotfix of an older line must be published with `--latest=false`); re-running `sign` may collide with its earlier artifact (dispatch on the tag instead); the hub's user unit does not retry after a failed start.

### What the reviewers found sound

- **Updater:** the plugin sources equal the locked crate; only a strictly newer stable version is offered and the signed version must match; one endpoint and one key, no test hook in release builds; the download cap holds; release notes are text; the Windows setup runs from a fresh temporary folder and leaves the data folder alone; the Linux installers carry the right bundle type; the macOS tarball has the expected layout.
- **Release pipeline:** the environment, its tag policy and secret placement are as documented; secrets are named only in the signing step; pull requests skip signing and publishing; `sign` restores no cache; signing and verification work end to end with the test key and refuse the wrong key and version; the `latest.json` and file set checks refuse extra, missing and foreign files; gitleaks over the history is clean; the hub deploy changes weaken nothing.
- **Webview:** the compiled permission list allows only event listen and unlisten among the plugin commands probed; remote origins get no command; the secret and command-count guards pass; no new command takes a URL, path or version; release notes are never rendered as HTML.
- **Settings and privacy:** no way was found to make a switched-off, scratch or unusable-settings run check by itself; a check downloads nothing; the request carries no identifier.

## v0.4.0 release pipeline rehearsal

Run 2026-11-27 with the published test key; the real key was not involved. It shows that the commands of the `sign`, `verify-signatures` and `publish` jobs work on real build artifacts. It does not show the GitHub secrets, the job wiring, or the draft, attestation, upload and publish steps.

**Dry run.** `gh workflow run release.yml --ref feature/m14-security-gate-v0.4.0`, run 46037126684 at `ab43bb8`: the four builds and both hub image builds passed; `sign`, `verify update signatures`, `publish` and the hub image push were skipped.

**Commands, on the `installers-*` artifacts of that run** (Git Bash on the Windows dev machine; the jobs run bash on `ubuntu-latest`):

| Step | Version 0.3.1, real names | The same files renamed to 0.4.0, with a changelog copy whose `[Unreleased]` became `[0.4.0]` |
|---|---|---|
| `verify-installers.sh --artifacts` | all 7 files present | not repeated (it takes the artifact folders) |
| `pnpm tauri signer sign --app-version <v>` on the four update files | 4 signatures | 4 signatures |
| `verify_update_signature` with the test configuration | 4 × `signature ok` | 4 × `signature ok` |
| the same with `src-tauri/tauri.conf.json` (the shipped key) | exit 1, "created with a different key" | exit 1 |
| `write-latest-json.mjs`, then `--check` | written, matches | written, matches; the four platforms, `notes` 359 bytes, equal to the whole changelog section |
| `verify-installers.sh --release` | all 12 files present | all 12 files present |
| `sha256sum -- *` | 12 lines | 12 lines |

Differences from the jobs: the shell and operating system; `verify_update_signature` ran in the Linux build container with `cargo run` without `--locked`; the Git Bash `sha256sum` marks files as binary (`*`) where Linux writes two spaces.

**No key material.** In the run's log (7279 lines) and in the seven installers as downloaded, plus the unpacked macOS tarballs and `.deb`, neither the first 40 characters of the test key file (the header every such key file starts with) nor the text `TAURI_SIGNING` occurs. The search does find the header in the key file itself. The compressed insides of the AppImage, the dmg files and the setup were not unpacked.

**Repository settings, read back with `gh api` and `gh secret list` (read only):**

| Setting | State |
|---|---|
| Environment `release-signing` | required reviewer (one user, self-review allowed); deployment policy: tag `v*` only; administrators can bypass (K7) |
| Secrets | `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in the environment; none in the repository, no organisation secret visible |
| Ruleset `release tags` (`refs/tags/v*`) | active, no bypass actor; blocks deletion, update and non-fast-forward; **no creation rule** (K11) |
| Immutable releases | enabled; `v0.3.1` and `v0.3.0` immutable |
| Actions | default token read; SHA pinning required; fork pull request runs need approval for all external contributors |
| Required checks on `dev` and `main` | `roadmap`, `rust`, `ui`, `tauri-build`, `cargo-deny`, `workflows`; `rust (windows)` is not among them |
| Collaborators with write access | 1 |

## v0.4.0 owner checks

Asked at the start of M14 (2026-11-27). Results are recorded under each check.

**Owner's answer (2026-11-27)** to the batch of open points, adopting the recommendations:

| Check | What | Decision |
|---|---|---|
| A | Key copy check (below) | run now; **passed** (2026-11-27) |
| B | Cmd+Q on the Mac (below) | run 2026-11-27: failed on v0.3.1 (row 105); fixed, **re-check passed**; the rest of the row accepted |
| C | "Check now" right after the v0.4.0 release on Windows, macOS and Linux (fix check 4) | run at the release; **passed** (2026-11-28) |
| D | Fix checks 1 to 3 | deferred to the release after v0.4.0 |
| E | M13 check 3: the first signed release run | run at the release (it cannot run earlier); **passed** (2026-11-28) |
| F | M13 check 4 on macOS and Linux (capability in the real app) | deferred |
| G | M13 checks 5 to 7 | stay deferred to the release after v0.4.0 |
| H | Earlier open checks: M7, M8 and M10 (roadmap blocks "Open manual checks (owner)"), and what "v0.3.1 result" lists as still unverified | deferred |

**GitHub setting (row 100):** the Windows job is required on `dev` since 2026-11-27 (set by the owner; the contexts read back include `rust (windows)`). The command was:

```
gh api -X POST repos/benjo-code/fernjo/branches/dev/protection/required_status_checks/contexts -f "contexts[]=rust (windows)"
```

The same command with `branches/main/` belongs to the release, once `main` holds the job; set earlier it would block a hotfix of v0.3.x. **Done 2026-11-28** (on the owner's yes; the contexts read back are `roadmap`, `rust`, `ui`, `tauri-build`, `cargo-deny`, `workflows` and `rust (windows)`).

**Results of C and E (2026-11-28).** C: the owner installed the published v0.4.0 and reports that "everything worked as expected"; asked back, this covers Windows, macOS and Linux (the AppImage), each showing "You have the latest version.". Steps, machines and the macOS build were not itemised, and it was not independently verified. E: "v0.4.0 result", "Release".

### Cmd+Q on the Mac (installed v0.3.x)

1. Connect an SSH session and press Cmd+Q. Does "Close fernjo?" appear?
2. Open fernjo again, connect, and use "Quit" in the app menu. Does the dialog appear?

Report each of the two with yes or no.

**Result (2026-11-27, owner, v0.3.1, SSH session connected): failed.** Cmd+Q and the menu's "Quit" both quit without asking (row 105).

**Re-check of the fix (2026-11-27, owner): passed**, all four steps below behaved as expected. Instructions: on the Mac, run the app from the download `installers-macos-x64` (Intel) or `installers-macos-arm64` (Apple Silicon) of `release.yml` run 46074522164, kept until 2026-12-04 (close the installed fernjo first; the build is unsigned like a release and uses the same data).

1. Connect an SSH session and press Cmd+Q: "Close fernjo?" appears. Choose "Keep open": the session still works.
2. Menu "fernjo", "Quit fernjo": the same dialog. Choose "Close": fernjo quits.
3. Open it again without connecting and press Cmd+Q: it quits at once.
4. In a text field (the quick connect field), Cmd+C and Cmd+V still copy and paste, and the menu bar still has Edit and Window.

### Checks for the fixes (1 not run; 2 and 3 passed on 2026-11-30)

A newer release than v0.4.0 is needed for the install itself, so checks 1 to 3 run at the release after v0.4.0, or earlier with the local test feed ("Update check against a local test feed" below). Checks 2 and 3 passed in the "v0.5.0 update run" (rebuilt versions, local feed).

1. **Failed install on Windows (rows 82, 84):** make the setup fail to start (for example block it with the virus scanner, or deny it with an application control policy) and install an update with a session connected. Expected: the window stays visible, shows "The update could not be installed.", the tabs come back disconnected with Reconnect, and starting fernjo again only brings that window to the front.
2. **Sessions connected at the end of a download (row 87):** expected: no dialog opens by itself; "Restart to update" asks "Install update?".
3. **Linux AppImage (row 92):** the AppImage offers "Update and restart", not the release page.
4. **Right after the v0.4.0 release, on Windows, macOS and Linux (row 83):** in the installed v0.4.0, Settings, "Updates", "Check now". Expected: "up to date". "Could not reach the update server" on one platform means that platform cannot update itself and needs a fix before users rely on it. **Done 2026-11-28:** passed on all three (check C above).

### Key copy check

**Result (2026-11-27): passed.** The owner signed the copy and sent the `.sig` content (not recorded here). At `f7a8e85`, `cargo run -p fernjo-core --example verify_update_signature -- src-tauri/tauri.conf.json crates/fernjo-core/tests/fixtures/update-sig/payload.bin <sig> --app-version 0.0.0` in the Linux build container printed `signature ok` (exit 0). Both controls failed as they must (exit 1): `--app-version 0.0.1` ("the signature is for version 0.0.0, expected 0.0.1") and the test configuration `crates/fernjo-core/tests/fixtures/update-sig/tauri.conf.json` ("created with a different key"). This proves the owner's copy of key and password, not the values stored in the GitHub secrets; those are first used at the release.

Shows that your copy of the update signing key and its password match the public key built into the app. It signs a copy of a committed test file as version `0.0.0`, which no installed app would accept. Run it on any machine with the repository, from its root. No key file is written, and the key and password do not reach the shell history.

PowerShell 7:

```powershell
git switch dev; git pull; pnpm install --frozen-lockfile --ignore-scripts
Get-FileHash crates/fernjo-core/tests/fixtures/update-sig/payload.bin
# expected: 1953C943FBA181D485BBCCC8F3F41D0E660127B1F79548DE46530DB826E99A63
$dir = Join-Path $env:TEMP fernjo-key-check; New-Item -ItemType Directory -Force $dir
Copy-Item crates/fernjo-core/tests/fixtures/update-sig/payload.bin $dir
$env:TAURI_SIGNING_PRIVATE_KEY = Read-Host -MaskInput 'private key'
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Read-Host -MaskInput 'password'
node node_modules/@tauri-apps/cli/tauri.js signer sign --app-version 0.0.0 "$dir\payload.bin"
Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
Get-Content "$dir\payload.bin.sig"
```

bash (on macOS start `bash` first):

```bash
git switch dev && git pull && pnpm install --frozen-lockfile --ignore-scripts
shasum -a 256 crates/fernjo-core/tests/fixtures/update-sig/payload.bin   # or sha256sum
# expected: 1953c943fba181d485bbccc8f3f41d0e660127b1f79548de46530db826e99a63
dir="$(mktemp -d)"
cp crates/fernjo-core/tests/fixtures/update-sig/payload.bin "$dir/"
read -rsp 'private key: ' TAURI_SIGNING_PRIVATE_KEY; echo
read -rsp 'password: ' TAURI_SIGNING_PRIVATE_KEY_PASSWORD; echo
export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
node node_modules/@tauri-apps/cli/tauri.js signer sign --app-version 0.0.0 "$dir/payload.bin"
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
cat "$dir/payload.bin.sig"
```

- The "private key" is the content of the key file (one line); paste it at the prompt, never into a command.
- Run the commands as written: the signing tool is started with `node` directly, not through `pnpm`, so no other package's program can run while the key is set. (Changed 2026-11-27; the first version of these steps used `pnpm tauri`.)
- Send only the content of `payload.bin.sig`. If signing fails, send only the error line, never a screenshot of the session.
- Afterwards clear the clipboard and the clipboard history, delete the folder with `payload.bin` and close the terminal.

Optional, only after the check passed: set both secrets again from the verified copy, pasting each value at the prompt (never as an argument):

```
gh secret set TAURI_SIGNING_PRIVATE_KEY --env release-signing --repo benjo-code/fernjo
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --env release-signing --repo benjo-code/fernjo
```

## v0.4.0 readiness

Date 2026-11-27. Branch `feature/m14-security-gate-v0.4.0`, pull request #65 to `dev`. Evidence taken at `c140113` (code at `be54b68`; the pipeline rehearsal at `5fd26dd`; `tools/` and `release.yml` are unchanged since); only documents change after it. This section prepares the release and does not perform it.

### Reusable checklist

- **Step 1, version and metadata:** not bumped here. The release branch changes `Cargo.toml` (`[workspace.package] version`, then commits the refreshed `Cargo.lock`), `package.json`, `CHANGELOG.md`, `crates/fernjo-hub/deploy/compose.yaml` and `fernjo-hub.container`; `bash tools/check-release-version.sh v0.4.0` runs there (all still say `0.3.1`). `cargo metadata --locked` and `pnpm install --frozen-lockfile` succeed; `LICENSE-MIT` and `LICENSE-APACHE` exist; the generated `THIRD-PARTY-NOTICES.md` (538,580 bytes) is in the `.deb` and both macOS tarballs of the dry run (the setup and the dmg files were not unpacked).
- **Step 2, documentation:** `README.md` ("Updating", "Privacy") and `SECURITY.md` ("Updates") were corrected against review P (row 94) and describe the second click with sessions connected; the shortcut table's source (`ui/src/lib/shortcuts.ts`) and the issue templates are unchanged since `v0.3.1`; `[Unreleased]` names milestone 13; `CLAUDE.md` records the lasting facts of this gate; `dotnet run tools/roadmap.cs -- check` is valid.
- **Step 3, build and test evidence:** the table below.
- **Step 4, security review:** "v0.4.0 security review" above (four independent reviewers, `/security-review`, rows 81 to 108). 0 open code-scanning alerts on the pull request, gitleaks over the history clean.
- **Step 8, no build paths:** "Check the binary for build paths" passed and the installer smoke tests passed in all four app builds of dry run 46074522164.
- **Final review of the branch** (a fresh reviewer over `5c59800..c8bd599`): nothing Critical or Important; one of its five Minors, an "Update and restart" click during a silent automatic check leaving the update window stuck, was raised to a gap of row 88 and fixed (`3c5d5fb`, `an_install_click_during_an_automatic_check_hears_how_it_ended`, seen failing first). Not changed: the M13 "Known residual limits" paragraph still names the uncapped feed (superseded by row 83); the commit-before-close order of `AppHost::go` is not pinned by a test; `USER_AGENT` is only checked by prefix; the tabs come back only when the UI's event subscription worked.
- **After the final review:** the fix for row 105 (`be54b68`, found by the owner's check B). Rated Low, so no second read; its tests and the gate below cover it, the menu itself only a Mac can show.

### Commands (at `c140113`)

| Command | Where | Result |
|---|---|---|
| `cargo build --workspace` | Linux build container | exit 0 |
| `cargo test --workspace` | Linux build container | exit 0: 1393 passed, 0 failed, 3 ignored (46 result lines; `fernjo-app` lib 455, `mac_menu` 2, `updater_feed` 30, `tauri_conf` 19, `verify_update_signature` 10); the SSH container tests skip here and run in CI |
| `cargo fmt --all --check` | Linux build container | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | Linux build container | exit 0 |
| `cargo clippy -p fernjo-app --lib --bins -- -D warnings` | Linux build container | exit 0 |
| `cargo deny check` | Windows dev machine | `advisories ok, bans ok, licenses ok, sources ok` |
| `pnpm test` | Windows dev machine | 64 files, 857 tests passed |
| `pnpm lint` | Windows dev machine | 281 files, 0 errors, 0 warnings |
| `pnpm audit --prod` | Windows dev machine | no known vulnerabilities |
| `bash tools/check-workflows.sh` | Windows dev machine | exit 0 |
| `bash tools/test-release-scripts.sh` | Windows dev machine | 162/162 passed |
| `dotnet run tools/roadmap.cs -- check` | Windows dev machine | valid and up to date |
| gitleaks 8.30.1 `detect` | container | 103 commits scanned, no leaks |
| CI run 46074522221 | GitHub | all jobs pass: `rust` (with the SSH container) 1393 passed, 3 ignored; `rust (windows)` 1365 passed, 3 ignored; `ui`, `tauri-build`, `cargo-deny`, `workflows` |
| CodeQL on the pull request | GitHub | `actions`, `javascript-typescript`, `rust` pass, 0 open alerts |
| `release.yml` dry run, 46074522164 (pull request) | GitHub | four app builds with smoke tests and both hub image builds pass; sign, verify, publish and image push skipped |
| Pipeline rehearsal on the artifacts of 46049705785 | dev machine and container | as in "v0.4.0 release pipeline rehearsal", now signing with `node node_modules/@tauri-apps/cli/tauri.js` as the workflow does: 0.3.1 and 0.4.0, 4 × `signature ok`, shipped key refused, `latest.json` written and checked (3,058 bytes; notes 565 bytes, the whole section), 12 files and 12 checksum lines |
| Key material and bundle type in the same run | dev machine and container | no test key header and no `TAURI_SIGNING` in the log or in the installers, the unpacked tarballs, `.deb` and AppImage; the AppImage binary is marked as AppImage and the `.deb` binary as deb (row 92 depends on it) |

The real update check against GitHub over HTTPS (`the_real_release_host_is_reached_over_https`) passed on Linux and, in CI run 46047410980, on Windows; `updater/feed.rs` has not changed since that run.

### Known gaps

| Gap | Disposition |
|---|---|
| Quit from the Dock, log out and shutdown on macOS (rest of row 105) | Still without a question and able to cut an install off; accepted by the owner 2026-11-27, on the backlog |
| The `release-signing` secrets on GitHub, the job wiring, and the draft, attestation, upload and publish steps | Never run; first at the release (check E). A failure leaves a draft; a workflow fix needs a new tag |
| A tag build without cache (row 96) | Never run; the first is the release (job timeout 60 minutes; cached builds took 11 to 17) |
| The install handover on Windows, macOS and Linux, the real window, and the failed-install and second-click behaviour (rows 82, 84, 87, 92) | Not run in a real app; checks D and G deferred to the release after v0.4.0 |
| The update check on macOS against GitHub (row 83) | Check C, right after the release |
| Tests on macOS | None: CI tests on Linux and Windows only; macOS code is compiled by the release builds |
| M13 check 4 on macOS and Linux (webview capability) | Deferred (check F) |
| Earlier open checks (M7, M8, M10, and "v0.3.1 result", still unverified) | Deferred (check H) |
| The fork pull request check of M11 row 73 (see row 101) | Not run |
| `rust (windows)` as a required check on `main` (row 100) | Set on `dev`; `main` with the release |
| Accepted findings: rows 86, 91, 97, 98, 102, 103, 104, 106, 107, 108 | Accepted by the owner 2026-11-27 (`Docs/DECISIONS.md`) |
| Earlier accepted items: administrators can bypass the signing environment, unsigned installers, `glib` Dependabot alert | Accepted |

### For the release run

- Do not use the version number of a rejected release again: its signed files are downloadable once `sign` has run.
- A hotfix of an older line is published with `--latest=false` ("M13: final review fixes").
- If re-running `sign` fails on its earlier artifact, dispatch the workflow on the tag instead.
- Run check C as soon as the release is published; a platform that cannot reach the feed cannot be repaired by an update.
- Once `main` holds the job, require `rust (windows)` there (row 100; command in "v0.4.0 owner checks" with `branches/main/`).

### Verdict

| Area | Verdict |
|---|---|
| Security review | Go: no High or Medium open (81, 82 and 83 fixed and read a second time); every Low fixed or accepted (the rest of row 105 on 2026-11-27); the `main` half of row 100 belongs to the release |
| Signing and pipeline | Go: the rehearsal and the key copy check (A) passed; the GitHub secrets, the job wiring and publishing are first run at the release (known gaps) |
| Installers | Go: dry run builds, smoke tests and build path check pass on all four platforms |
| Documentation | Go |
| Repository settings | Go: environment, tag policy, secrets and immutable releases read back as documented; the Windows check is required on `dev` |
| Owner checks | A and the re-check of B passed. **Open, run at the release:** C ("Check now" on Windows, macOS and Linux) and E (the first signed release run). **Deferred by the owner:** D (fix checks 1 to 3), F (M13 check 4 on macOS and Linux), G (M13 checks 5 to 7) and H (the earlier open checks of M7, M8, M10 and "v0.3.1 result") |
| **Overall** | **Go** for releasing v0.4.0, with the known gaps above, on the owner's instruction. Signing in GitHub, publishing and the update itself have never run |

## v0.4.0 result

Date 2026-11-27. Branch `release/v0.4.0` from `dev` (`dbde162`); plan `Docs/superpowers/plans/2026-11-27-release-v0.4.0.md`, design `Docs/superpowers/specs/2026-11-27-release-v0.4.0-design.md`. The commands ran on the planning commit `d01fec6` plus the release edits: version `0.4.0` in `Cargo.toml` (`Cargo.lock`: nine workspace crates, only their `version` lines changed), `package.json` and both hub deploy files, `CHANGELOG.md` `[0.4.0] - 2026-11-28` (the expected publishing day), README (status line and the file list under "Install"), `Docs/hub.md` (image tag in its commands; the "Verify the image" command held a literal `\n` instead of a line break since M12) and roadmap release `0.4.0` done. `tools/test-release-scripts.sh`, `tools/check-workflows.sh` and gitleaks ran again at `7902a85`.

| Command | Where | Result |
|---|---|---|
| `bash tools/check-release-version.sh v0.4.0` | Windows dev machine | exit 0, "version 0.4.0 matches Cargo.toml, package.json, compose.yaml and fernjo-hub.container" |
| `cargo fmt --all --check` | Linux build container | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Linux build container | exit 0 |
| `cargo clippy -p fernjo-app --lib --bins --locked -- -D warnings` | Linux build container | exit 0 |
| `cargo build --workspace --locked` | Linux build container | exit 0 |
| `cargo test --workspace --locked` | Linux build container | exit 0: 1393 passed, 0 failed, 3 ignored (46 result lines) |
| `pnpm install --frozen-lockfile` | Windows dev machine | exit 0 |
| `pnpm test` | Windows dev machine | 64 files, 857 tests passed |
| `pnpm lint` | Windows dev machine | 281 files, 0 errors, 0 warnings |
| `pnpm audit --prod` | Windows dev machine | no known vulnerabilities |
| `cargo deny check` | Windows dev machine | `advisories ok, bans ok, licenses ok, sources ok` |
| `bash tools/check-workflows.sh` | Windows dev machine | exit 0 |
| `bash tools/test-release-scripts.sh` | Windows dev machine | 162/162 passed (one Unix permission case skips under Git Bash) |
| `dotnet run tools/roadmap.cs -- check` | Windows dev machine | valid and up to date |
| gitleaks 8.30.1 `detect` | container | 64 commits scanned, no leaks |

Not run here: the live SSH container tests (CI job `rust`), the RDP tests that need a host (skip without `FERNJO_TEST_RDP_ADDR`, also in CI) and the Windows-only Rust code (CI job `rust (windows)`).

**Found by this gate.** The first run of `tools/test-release-scripts.sh` failed with 160/162: two hub deploy checks had the image tag `0.3.1` written into them, so the version bump failed them (this is the first bump since M12 added the checks). On the owner's decision (2026-11-27) they now accept any `X.Y.Z` tag that both deploy files share (`7902a85`); `check-release-version.sh` still compares that tag with the release version. Nine scratch variants of the two deploy files behaved as expected, three of them wrong before the change.

**Branch review** (a fresh reviewer over `dbde162..7fe54ef`): nothing Critical. Fixed afterwards: the release was dated the day of the gate although it cannot be published before 2026-11-28, and "it is the last manual update" did not except the installs that cannot update themselves. Not changed: the hub deploy checks no longer catch both deploy files drifting to the same wrong version between releases (the release run still does), and the gate table's gitleaks run is on `7902a85`.

**Delta since the M14 evidence** (`c140113`): documents, the version files and the two deploy files, plus `tools/test-release-scripts.sh` (the change above). No file under `crates/*/src`, `src-tauri/src` or `ui/src`; `release.yml` unchanged. The `security-review` skill, scoped to that change, found nothing.

- `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open" --jq length`: `0`. Open Dependabot alert: `glib` GHSA-wrw7-89jp-8q8g, accepted since M0. No open pull request.
- CI on `dev` at `dbde162`: `CI`, `CodeQL` and `Roadmap` completed with success.

**Known gaps** (carried over from "v0.4.0 readiness", brought up to date)

| Gap | Disposition |
|---|---|
| The `release-signing` secrets on GitHub, the job wiring, and the draft, attestation, upload and publish steps | Done: first run on the release run of 2026-11-28 without a rerun (see "Release" below) |
| A tag build without cache (row 96) | Done: the four builds took about 10 to 12 minutes (job timeout 60) |
| "Check now" against GitHub from the installed v0.4.0, macOS included (row 83) | Done: check C passed (owner, 2026-11-28) |
| Installing an update through the app on Windows, macOS and Linux, the real window, the failed-install and second-click behaviour (rows 82, 84, 87, 92) | Not run in a real app; checks D and G deferred to the release after v0.4.0 (CHANGELOG says the install is untried) |
| Quit from the Dock, log out and shutdown on macOS (rest of row 105) | Without a question; accepted by the owner, on the backlog |
| Tests on macOS | None: macOS code is compiled by the release builds only |
| M13 check 4 on macOS and Linux (webview capability) | Deferred (check F) |
| Earlier open checks (M7, M8, M10, and "v0.3.1 result", still unverified) | Deferred (check H) |
| The fork pull request check of M11 row 73 (see row 101) | Not run |
| Performance not re-measured since v0.1.1 | Not re-run; CHANGELOG and README claim no number for 0.4.0 |
| `rust (windows)` as a required check on `main` (row 100) | Done: required on `dev` and `main` (2026-11-28) |
| Accepted findings: rows 86, 91, 97, 98, 102, 103, 104, 106, 107, 108 | Accepted by the owner 2026-11-27 (`Docs/DECISIONS.md`) |
| Earlier accepted items: administrators can bypass the signing environment, unsigned installers, `glib` Dependabot alert | Accepted |

**Verdict**

| Area | Verdict | Reasoning |
|---|---|---|
| Security review | Go | No High or Medium open (see "v0.4.0 readiness"); the only code in the delta is a test script; 0 open code-scanning alerts, gitleaks clean |
| Installers | Go | The dry run of the release pull request passed; the release run then built, smoke-tested, attested and published them (see "Release" below) |
| Docs | Go | README, CHANGELOG, `Docs/hub.md`, `SECURITY.md` and the roadmap match the release; statements about the published files become true with the release |
| Performance | Not re-run | No claim is made for v0.4.0 |
| Repository settings | Go | As read back in "v0.4.0 release pipeline rehearsal"; checked again before the tag |
| Signing, publishing, assets, check C | Done after the tag | See "Release" below |

**Overall: no unfixed High or Medium finding and no blocker for v0.4.0 from the checks run here. The pull request to `main` and the tag wait for the owner's instruction.**

**Release (2026-11-28, on the owner's instructions: yes to the pull request after the gate report, yes to the tag and the back-merge at Stop B).** Times are GitHub's (UTC).

- Release PR [#66](https://github.com/benjo-code/fernjo/pull/66) (`release/v0.4.0`, head `4ff8af1`) merged into `main` with a merge commit, `80085d2` (parents `14469ed` and `4ff8af1`; same content as the branch head). All checks passed: `roadmap`, `rust` (1393 passed, 3 ignored), `rust (windows)` (1365 passed, 3 ignored), `ui`, `tauri-build`, `cargo-deny`, `workflows`, CodeQL `analyze` for `actions`, `javascript-typescript` and `rust` and the `CodeQL` result (0 open alerts, nothing dismissed). Release dry run [46123714305](https://github.com/benjo-code/fernjo/actions/runs/46123714305): "Check the binary for build paths" and the installer smoke test `success` on all four app builds, both hub image builds passed; `sign`, `verify update signatures`, `publish` and the hub image push skipped by design. GitHub deleted the remote release branch on merge. `CI`, `Roadmap` and `CodeQL` then passed on `80085d2` on `main` (runs 46125204073, 46125204098, 46125204047).
- Tag `v0.4.0` on `80085d2` (`git ls-remote` shows the same hash), then the draft release at once with the short hand-written notes (they differ from the plan's text in one point: a copy in a folder fernjo cannot write to is named next to the `.deb` install as not updating itself).
- `release.yml` run [46126735152](https://github.com/benjo-code/fernjo/actions/runs/46126735152), first attempt, all `success`: the four app builds (cache step skipped; build paths and smoke tests passed), both hub image builds, `hub image (push)`, `sign update files` (the owner approved the `release-signing` deployment), `verify update signatures` and `publish`. This was the first run of signing, signature verification, `latest.json` and a tag build without cache.
- [v0.4.0](https://github.com/benjo-code/fernjo/releases/tag/v0.4.0), published 2026-11-28T08:52:37Z: not a draft or prerelease, marked latest, immutable, 13 assets (`fernjo_0.4.0_x64-setup.exe`, `fernjo_0.4.0_aarch64.app.tar.gz`, `fernjo_0.4.0_x64.app.tar.gz` and `fernjo_0.4.0_amd64.AppImage`, each with its `.sig`; `fernjo_0.4.0_aarch64.dmg`, `fernjo_0.4.0_x64.dmg`, `fernjo_0.4.0_amd64.deb`, `latest.json`, `SHA256SUMS`).
- Downloaded into an empty folder: `sha256sum -c SHA256SUMS` 12 times `OK`; `bash tools/verify-installers.sh 0.4.0 --release <dir>` exit 0; `node tools/write-latest-json.mjs --check 0.4.0 <dir>` matches; the feed's `notes` equal the whole CHANGELOG section. `releases/latest/download/latest.json` is byte-identical to the asset and each of its four URLs answers 200; `cargo test -p fernjo-app --test updater_feed --locked -- --ignored the_real_release_host_is_reached_over_https` 1 passed (Linux build container).
- Signatures: `verify_update_signature` with the shipped `src-tauri/tauri.conf.json` and `--app-version 0.4.0` printed `signature ok` for all four signed files; the control with `--app-version 0.3.1` exits 1.
- Provenance: `gh attestation verify <file> --repo benjo-code/fernjo --signer-workflow benjo-code/fernjo/.github/workflows/release.yml --source-ref refs/tags/v0.4.0` exit 0 on all 12 files other than `SHA256SUMS`, `latest.json` included; with `refs/tags/v9.9.9` exit 1 (setup and `latest.json`).
- Hub image: `ghcr.io/benjo-code/fernjo-hub` `0.4.0`, `0.4` and `latest` have one digest, `sha256:efc900b69cb838ba4ccbdb5b7a310ff9b9bbeca405c9eb1a0c4d9074f81cc6b1`, with `linux/amd64` and `linux/arm64`; the same attestation check on `oci://…:0.4.0` exits 0 (control exit 1); `ENGINE=docker bash tools/smoke-hub-image.sh` on that image: `smoke: ok`.
- Back-merge PR [#67](https://github.com/benjo-code/fernjo/pull/67) (`main` into `dev`) merged with a merge commit, `02950d2`; all its checks passed, `origin/main` is an ancestor of `origin/dev` and both held the same content.
- Owner check C passed and `rust (windows)` is required on `main` ("v0.4.0 owner checks"). The owner also reported a blank icon in the dock and start menu on KDE Plasma (roadmap milestone 14.1) and asked for an online indicator for hosts (roadmap backlog).

Still unverified after the release: installing an update through the app on any platform (it runs with the release after v0.4.0, checks D and G), M13 check 4 on macOS and Linux (F), the earlier owner checks (H), tests on macOS, the fork pull request check of M11 row 73 and performance for 0.4.0.

## v0.5.0 security review

### Checks (2026-11-30, at `3fe260c`)

Windows dev machine unless another place is named. The commits made while the checks ran change documents only.

| Check | Where | Result |
|---|---|---|
| `/security-review` over `v0.4.0..HEAD` (run by a fresh agent; `origin/HEAD` is `origin/main` = `v0.4.0` = `80085d2`) | dev machine | covered all 127 files of `git diff --name-only v0.4.0..HEAD`; no finding at the skill's reporting threshold (8 of 10); three Medium candidates below it, not refuted, taken into triage; 62 candidates examined and rejected, three of them borderline and taken along |
| `cargo deny check` (cargo-deny 0.22.0) | dev machine, native | `advisories ok, bans ok, licenses ok, sources ok`; no new ignore |
| `pnpm audit --prod` (pnpm 12.21.0) | dev machine | no known vulnerabilities |
| `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open"`, and for `ref=refs/pull/80/merge` | GitHub | 0 and 0 |
| CodeQL on pull request 80 (`actions`, `javascript-typescript`, `rust`) | CI | passed, 0 results each |
| `gh api "repos/benjo-code/fernjo/dependabot/alerts?state=open"` | GitHub | 1: `glib` GHSA-wrw7-89jp-8q8g (medium), accepted since M0 |
| `bash tools/check-workflows.sh` | dev machine | exit 0 |
| `bash tools/test-release-scripts.sh` | Git Bash on the dev machine; CI job `workflows` | 164/164 passed; job passed |
| gitleaks 8.30.1 `detect` with `.gitleaks.toml` | container | **exit 1:** 80 commits scanned, 4 matches of `generic-api-key`, all in `crates/fernjo-import/tests/fixtures/mremoteng-1.76.20-vectors.json` (commit `83dd78f`): made-up texts under made-up passwords, encrypted by mRemoteNG 1.76.20. The file is not on the allowlist; no workflow runs gitleaks. Taken into triage |
| `cargo test -p fernjo-app` | dev machine, native | 521 + 2 + 19 + 30 passed, 0 failed, 1 ignored; `command_table_covers_every_tauri_command`, `no_response_contains_a_secret` and `no_sftp_command_takes_a_local_path` among them. The tests that need the SSH container return early here and run in CI job `rust` |
| The new commands in the no-secret guard, by reading `vault_commands.rs` | dev machine | in `table()`: `sftp_open`, `sftp_navigate`, `sftp_new_folder`, `sftp_rename`, `sftp_delete`, `sftp_upload_dropped`, `sftp_cancel`, `sftp_answer`, `sftp_clear_finished`. Exempt (they take an `AppHandle` for the dialog) and covered through their plain functions in `table()`: `sftp_download` (`sftp_download_to`), `sftp_upload` (`sftp_upload_paths`), `export_mremoteng` (`export_mremoteng_to`, whose entry also scans the written file) |
| Secrets in files, logs, events and web storage, by reading and by searching the lines added since `v0.4.0` | dev machine | nothing secret reaches them: `fernjo-core`, `fernjo-sync`, `fernjo-vault`, `fernjo-fs`, `fernjo-hub`, the sync commands, `app_settings.rs` and `open_tabs.rs` are unchanged, so `connections.json`, `settings.json` and sync data gained no field; no added product line logs or writes web storage (the layout store keeps one more width); the SFTP commands take no secret, and job events, reports and errors carry file names and fixed sentences (upload report lines also the local path of a failed or renamed item); the export writes passwords only encrypted into the chosen file and returns the file name and a report |
| Release script check fix (M17, first task) | Git Bash on the dev machine | before: `release_checks_survive_a_large_job_block` and `release_checks_do_not_pipe_from_a_block` failed (the first reproduces the random failure: the reader stops early and `pipefail` fails the check); after: 164/164; with `job_block` emptied, every check that failed before still fails; with `hub-image` removed from the `needs` of `publish`, `release_publish_waits_for_the_hub_image` fails |
| CodeQL result check on pull request 80 at `c2d5ccf` | CI | failed on 2 new alerts, #249 and #250 (`rust/hard-coded-cryptographic-value`: a made-up password in `tests/export_plan.rs`); dismissed as "used in tests" on the owner's word (2026-11-30) |
| gitleaks 8.30.1 `detect` again, after the fix of row 122 | container | 108 commits scanned, no leaks found |
| Real-app look at the fixes of rows 120, 121, 127, 132 and 151 | dev machine: `pnpm tauri build --no-bundle` at `d0547f0`, scratch `FERNJO_DATA_DIR`, the DevTools port, window messages to the app's own windows, the SSH test container | results in the rows; the app and the container were stopped afterwards |

### Findings

Five independent reviewers (fresh, read-only, each with only its own brief: the M17 threat model, its files and questions, the severity scale and the known items) read `v0.4.0..HEAD` at `3fe260c`: **F1** SFTP against a hostile server (0 High, 1 Medium, 0 Low), **F2** SFTP local files (1 Medium, 3 Low), **F3** app side (1 Low), **F4** mRemoteNG export and import (1 Medium, 2 Low), **F5** web view and AppImage entry (1 Medium, 5 Low). **S** marks `/security-review` (three Medium candidates below its threshold), **G** the secret scan, **K** a known item that went to triage. No High was reported. Severity scale: High = secret disclosure, code execution, authentication or signature bypass, or data loss reachable by an adversary of the threat model; Medium = denial of service or integrity loss needing an unusual position, or a missing defence layer; Low = hardening, or needs local write access or a user mistake. Each finding was checked against the source before the ruling; rows 109 and 110 were also reproduced. Rows marked `fix` were fixed during the review. Every other row was put to the owner with a proposal and the remaining risk and answered on 2026-11-30 (`Docs/DECISIONS.md` "M17: owner decisions on the security review"); nothing was fixed or accepted before that answer. Rows 149 to 151 also describe the released v0.4.0 and were held out of the repository until then; row 152 came out of the second read of row 111.

| # | area | finding | severity (reviewer → ruling) | decision | fixed in |
|---|------|---------|----------|----------|----------|
| 109 | SFTP, memory | **A server that answers requests it never read makes memory grow without limit** (F1). `russh-sftp` queues what is written without a bound and a reply completes a request whether or not it left; fernjo takes replies as its only back-pressure and accepts a handle of any length. Opening the panel is enough. Reproduced: a 64 MiB upload stayed in memory while the server had received 98 KB, and the job ended as done. | Medium → Medium | fix | `dc43e8c`, `d980f43`, `b909002`; `requests_the_server_never_reads_do_not_pile_up`, `requests_the_server_reads_too_slowly_do_not_pile_up`, `an_honest_server_with_many_requests_under_way_stays_connected`, `a_handle_longer_than_the_protocol_allows_ends_the_client`, `only_a_packet_that_left_whole_counts_as_sent`. Second read: the first version did not hold (it counted estimated bytes; a server reading as much as estimated grew it to 98 MB); the rework holds (at most about 16 MiB per tab) |
| 110 | File drop | **The page can name local files through a drag it starts itself** (S, F3). A script in the web view makes an element draggable with a `file:` address; after one drag by the user, `sftp_upload_dropped` uploads that file. This contradicts "only a dialog or a drop names local files". Reproduced on Linux (WebKitGTK 2.50.4) with the same `wry` 0.57.2 handler in a virtual display: `/etc/hostname` arrived as a dropped file. Not tried on macOS or Windows. Needs script running in the page, for which no way is known. | Medium candidate and Low → Medium | fix: refuse a drag that started in the app (Linux). macOS: owner check, passed (2026-11-30) | `fc9fab6`, `d3d40a0`; `a_drop_of_a_drag_the_app_started_is_ignored`, `the_app_asks_linux_where_a_drag_began`, and on Linux a probe with `wry` and the app's own function (page drags refused, a drag from another program accepted). Second read: holds, also in the built app under X11 and Wayland; its two Lows (data of an earlier slow drag, weak pins) fixed afterwards (`d3d40a0`), checked by tests and the container probe under X11, not again in the built app. macOS: owner check passed (2026-11-30) |
| 111 | SFTP, upload | **A replaced file keeps setuid, setgid and sticky, now on a file the uploader owns** (S, F2). Another account on the server prepares a mode 4755 file in a shared folder; after "Replace" it runs with the uploader's rights (root for a root login). The question shows neither owner nor mode. The mask was a recorded design call; this consequence was not named. Effect on a real server inferred, not run. | Medium and Medium → Medium | fix | `029e292`, `2eda458`; `setuid_setgid_and_sticky_are_not_carried_to_the_new_file`, `a_replacement_is_private_while_it_is_written`, `dropped_bits_crowd_out_no_failure`. Second read: holds; its report and test points fixed |
| 112 | SFTP, delete | **A recursive delete can be redirected by a folder swapped for a link** (S). Delete walks first and then removes by path without looking at the parent folders again, so the window lasts until each removal, longer than "as long as the walk" in the recorded M16 limit. Another account on the server could make the user delete files elsewhere. | Medium → Medium | fix: narrow the window | `f88684e`, `33ad679`, `1615ac6`; the tests of `sftp_ops.rs` around a folder swapped for a link (among them `a_swap_just_before_the_folder_is_resolved_is_noticed`, `a_folder_is_asked_about_after_each_removal_is_there`, `a_folder_swapped_further_up_during_the_removals_costs_at_most_one`) and the OpenSSH container tests. Second read: the first version did not hold (4 of 5 real trials deleted outside the tree); the rework holds (200 of 200 files kept in 5 trials; a sweep of 16 delays lost at most one, and said so). What remains: a removal under way during a swap; a folder replaced by a real folder; on a server whose `realpath` follows no links, a folder further up swapped during the removals |
| 113 | UI | **Keys typed for the shell can answer the overwrite question with "Replace all"** (F5). The dialog focuses no button, but Tab, Tab, Enter (typed as the question appears) lands on "Replace all"; a click already on its way answers at once. | Medium → Medium | fix | `54f8869`, `edbbb5f`, `9bf4586`; the keyboard tests of `OverwriteDialog.test.ts`. Second read: the first version still reached "Replace all" three ways; the rework holds, its three Lows fixed. What remains: a rule of time, so keys typed after a pause of 0.7 s count |
| 114 | Export | **A folder export with passwords writes a password inherited from above that nothing in it uses** (F4), also for an empty folder, with its user name and domain, and no report line names it. | Medium → Medium | fix | `b7b3472`, `db65d5e`; `a_chosen_folder_gets_no_inherited_credential_that_nothing_in_it_uses`, `a_chosen_folder_keeps_its_own_credential`, `a_chosen_folder_gets_no_name_from_an_inherited_key_that_no_ssh_connection_takes`. Second read: holds; its three Lows fixed |
| 115 | SFTP, question and report | **The overwrite question names only the file** (F2): not its folder, not a link's target; one "Replace all" on a link replaces targets never shown, and the report stays empty. | Low → Low | fix: a report line for every file replaced through a link; the question is accepted as it is (owner, 2026-11-30) | `1fa8982`; `replacements_through_links_are_all_named_and_crowd_out_no_failure`, `a_link_to_a_file_replaces_its_target`. The panel counts such a line among its "problems" |
| 116 | SFTP, download | **Downloaded files are not marked as coming from the network** (F2, S): no Mark-of-the-Web on Windows, no quarantine attribute on macOS. | Low → Low | accepted (owner, 2026-11-30) | |
| 117 | SFTP, memory | **A hostile server can make a folder download hold much memory** (F2): two full local paths per folder; about 0.9 to 2.8 GB at the item limit (extrapolated). | Low → Low | accepted (owner, 2026-11-30) | |
| 118 | Export, UI | **The export form names only names, hosts and user names as readable** (F4); descriptions and domains are readable too. | Low → Low | fix (owner, 2026-11-30) | `5a7e838`; `mremoteng_export_of_everything_sends_no_password` and `passwords_need_12_matching_characters` read the sentence |
| 119 | File dialogs | **The folder pickers for "Upload folder" and "Download" have no title** (F5, S): a page script could open one where the other is expected, and a folder would leave the device. | Low → Low | fix (owner, 2026-11-30) | `5b854d1`; `a_file_dialog_says_what_it_does_and_names_the_server`, `a_dialog_title_takes_the_connections_name_cut_to_one_short_line`, `both_file_dialogs_are_given_their_title`. Titles not looked at in a real dialog |
| 120 | UI, names | **Server names that differ only in spaces or invisible characters look the same** (F5) in the list and the delete confirmation. | Low → Low | fix: spaces are shown; invisible characters accepted (owner, 2026-11-30) | `31ee5f7`; `show_their_spaces_as_they_are`. In a release build with the test SSH server: two spaces and a leading space show in the list |
| 121 | UI, dialogs | **A very long server name pushes the buttons of the delete and rename dialogs off the window** (F5); Cancel keeps the focus. | Low → Low | fix (owner, 2026-11-30) | `31ee5f7`; `however_long_leave_the_buttons_of_a_dialog_in_the_window`. In a release build at 900x600, with a name of 1024 characters put into the title: the title scrolls and both buttons of the delete and rename dialogs stay in the window |
| 122 | Secret scan | **The secret scan reports four matches in an M15 test file** (G): made-up data encrypted by mRemoteNG, missing from the allowlist, so the release step "the history scan is clean" fails. | Low → Low | fix (owner, 2026-11-30) | `61db1f3`; the history scan with gitleaks 8.30.1 over 108 commits: "no leaks found" (4 matches before) |
| 123 | SFTP, limits | **The "M16: accepted limits of the SFTP file panel"** (K), with rows 110 and 112 correcting its sentences about drops and about delete. | known → Low | accepted (owner, 2026-11-30) | |
| 124 | UI | An error that is never shown uses the file panel's "not connected" sentence for terminal input (K). | known → Low | accepted (owner, 2026-11-30) | |
| 125 | UI | Two refusals are not full sentences (K). | known → Low | fix (owner, 2026-11-30) | `5b854d1`; `the_refusals_of_the_panel_are_sentences` |
| 126 | UI | No transfer mark on the Files button while the vault view is open (K). | known → Low | accepted (owner, 2026-11-30) | |
| 127 | UI | A deep breadcrumb clips the current folder (K). | known → Low | fix (owner, 2026-11-30) | `31ee5f7`; `a long path is scrolled to the folder that is shown, also after a resize`. In a release build, 22 steps deep, at 1280x800 and 900x600: the current folder is inside the path bar |
| 128 | UI | Dragging the splitter in a narrow window overwrites the stored panel width (K). | known → Low | accepted (owner, 2026-11-30) | |
| 129 | UI | Focus falls to the page after "Cancel" or "Clear finished" in the transfer list (K). | known → Low | accepted (owner, 2026-11-30) | |
| 130 | UI | No keyboard way from the terminal to the file list (K). | known → Low | accepted (owner, 2026-11-30) | |
| 131 | UI | "0 B of 0 B" for empty files (K). | known → Low | accepted (owner, 2026-11-30) | |
| 132 | UI | The default right-click menu may offer "Reload" outside the tree, list, terminal and remote desktop (K; unverified). A reload ends all sessions. | known → Low | confirmed, fix (owner, 2026-11-30) | `d0547f0`; `the_web_views_own_menu_opens_only_over_a_text_field`, `context-menu.test.ts`. Checked in the build of `c2d5ccf` (WebView2, German): right-clicking an empty area offered "Aktualisieren" (Reload); the menus over a text field and over selected text did not. In a release build with the fix: no menu on empty areas, the field menu as before. Not checked on macOS or Linux |
| 133 | SFTP engine | A channel the server confirms after the connect timeout stays open until the connection ends (K; F1: not worse than recorded). | known → Low | accepted (owner, 2026-11-30) | |
| 134 | SFTP engine | One unreadable entry fails a whole local folder on upload (K). | known → Low | fix (owner, 2026-11-30) | `87fe068`; `an_entry_that_cannot_be_asked_about_is_left_out_alone`, and on Linux as an unprivileged user `an_entry_that_cannot_be_asked_about_does_not_fail_its_folder` (failed before) |
| 135 | SFTP engine | Name checks are quadratic on huge folders when a listing fails (K). | known → Low | accepted (owner, 2026-11-30) | |
| 136 | SFTP engine | A failing random source for temporary names panics (K). | known → Low | accepted (owner, 2026-11-30) | |
| 137 | Tests | The fallback for volumes without hard links is untested (K). | known → Low | accepted (owner, 2026-11-30) | |
| 138 | Tests | The Windows short-name test skips silently on volumes without short names (K). | known → Low | accepted (owner, 2026-11-30) | |
| 139 | Export, UI | "Include passwords" stays ticked when the dialog is opened again (K). | known → Low | fix (owner, 2026-11-30) | `5a7e838`; `include_passwords_starts_unticked_each_time_the_form_opens` |
| 140 | Export, UI | A chosen folder that vanished shows a blank choice; the export is refused on purpose (K). | known → Low | accepted (owner, 2026-11-30) | |
| 141 | Tests | The guard against a second export while one runs is untested (K). | known → Low | accepted (owner, 2026-11-30) | |
| 142 | UI | The report lists of the import and export dialog cannot be reached with Tab: the dialog's focus loop leaves them out (K). | known → Low | fix (owner, 2026-11-30) | `5a7e838`; `tab_reaches_an_open_report_list` |
| 143 | Import | An entry stripped of its domain keeps a `user@domain` name (K). | known → Low | accepted (owner, 2026-11-30) | |
| 144 | Export | The writer checks the size per node, so memory can reach about six times the limit (K). | known → Low | accepted (owner, 2026-11-30) | |
| 145 | Export | An unsupported colour depth is written as 32 without a report line (K). | known → not a defect | none: fernjo holds only 16, 24 and 32 (tree operations refuse others, every loader drops them, the importer maps only these), so the fallback is reached only for "unset" | |
| 146 | Tool | The check mode of `tools/mremoteng-vectors.cs` accepts an empty expected list and does not compare node kind (K). | known → Low | accepted (owner, 2026-11-30) | |
| 147 | Tests | The round-trip tests carry their own copy of the `connect_plan.rs` rules (K). | known → Low | accepted (owner, 2026-11-30) | |
| 148 | Layout | At 900x600 with an empty tree the sidebar footer overflows by 7 px (K). | known → Low | accepted (owner, 2026-11-30) | |
| 149 | Export target | **A loopback share path gets past the guard of fernjo's folders** (F4): the guard compares path spellings, so a target such as `\\localhost\C$\…` into a data folder is allowed; a guarded folder that does not exist yet also passes in another letter case. The same guard in v0.4.0 for the connections and backup exports. | Low → Low | accepted (owner, 2026-11-30) | |
| 150 | Linux AppImage | **The application menu dialog passes the AppImage path to GTK as a format string** (F5): a `%` in the folder or file name can garble the text or crash fernjo at every start. Also in v0.4.0. Read in the sources of `rfd` 0.17.2, not run on a Linux desktop. | Low → Low | fix (owner, 2026-11-30) | `5ac5168`; `gtk_gets_the_dialog_text_with_every_percent_sign_doubled`, `the_dialog_is_shown_with_the_doubled_text`. Not run on a Linux desktop |
| 151 | Reload keys | **The keyboard's browser "Refresh" key is not held back** (F5): the web view may reload and end all sessions. v0.4.0 held back no reload key. | Low → Low | fix (owner, 2026-11-30) | `2903806`; `the browser's own Refresh key, with any modifier`, `the_browsers_refresh_key_is_swallowed_everywhere`. In a release build a posted `VK_BROWSER_REFRESH` reached the page as `BrowserRefresh` and was held back; with the block switched off it did not reload either (the F5 control did), nor did the Refresh app command, so whether a real key reloads WebView2 stays unverified |
| 152 | SFTP, upload | **A replaced file keeps group and other write bits** (second read of row 111): another account prepares a 0777 file; after "Replace" the new file, now the uploader's, can still be written by it. | Low → Low | accepted (owner, 2026-11-30) | |
| 153 | Tests | **A server test asks for a folder before it reads the shell's output** (CI at `c493a1f`): `a_cut_connection_loses_the_client` of M16 failed with "home timed out"; unread output holds up the whole connection. Reproduced: with output waiting, the order as committed fails and reading the output first passes. | Low → Low | fix (owner, 2026-11-30) | `72374e4`; `a_cut_connection_loses_the_client`. Native Windows with the SSH test container: with shell output made to wait (a temporary line in the test) the old order failed with "home timed out" and the new order passed; without it the `fernjo-ssh` tests: 302 passed |

Open question of M15 (not a finding, asked with the batch): should the importer keep an empty, non-inherited user name or domain as a blank setting, so that a local account does not take its folder's domain? **Answered (owner, 2026-11-30): left as it is for v0.5.0.**

Known items with an earlier disposition were not rated again: v0.4.0 row 98 (backlog), the `glib` alert, unsigned installers, the rows accepted in earlier reviews.

Noted by the reviewers, not counted as findings: upload report lines carry the full local path of a failed or renamed item; a session opened during the up to 3 s sync push before an update install is neither closed nor waited for (sessions behave so in v0.4.0); a dropped file whose name is not UTF-8 probably fails to upload on Linux (not tried); the no-secret guard runs the file commands on a session without a credential (they hold none); under "Replace all" an upload does not notice a folder swapped in the middle of a job (inside the recorded limit); a page script can answer the overwrite question of a download the user started (threat model, accepted).

### What the reviewers found sound

- **SFTP against a hostile server:** packet decoding refuses oversize and malformed packets without a panic (3 000 000 random packets); names and paths are checked on the way in; listing and job caps hold; delete never follows a link it has seen; a bad server cannot freeze the terminal beyond the recorded 5 s; `russh-sftp` matches the lock checksum.
- **SFTP local files:** hostile names stayed inside the target folder on NTFS (device names, streams, separators, short names); nothing is written through a link below the target; overwrite approval is bound to the file and checked again; part files are exclusive, owner-only while written and removed on failure.
- **App side:** no command takes a local path; jobs are bound to their connection, cancelled and awaited; close, quit, restart and update install wait or hold as designed; the guard counts match.
- **Export and import:** only passwords are encrypted, each with a fresh salt and nonce; no private key is read; hostile names are escaped (2400 random nodes read back by the importer and a strict XML reader); the M15 importer changes never change which host receives a password.
- **Web view:** CSP, capability and window configuration are unchanged; server names are rendered as text; a held key confirms nothing destructive; the AppImage entry change is the dialog text only.

## v0.5.0 owner checks

**Owner's answer (2026-11-30)** to the batch of open points, adopting the recommendations (`Docs/DECISIONS.md` "M17: owner decisions on the security review"). Results are recorded under each check.

| Check | Decision |
|---|---|
| File panel on macOS and Linux (below) | run; **passed** (2026-11-30) |
| Forged drop on macOS (row 110) | run, together with the update run (steps in "v0.5.0 update run"); **passed** (2026-11-30) |
| M13 checks 5 and 7, and checks 2 and 3 of "v0.4.0 owner checks" ("Checks for the fixes"): the update through the window, its look, sessions connected, the AppImage | run, with the update run; **passed** with the local test feed (2026-11-30); check 5 with the real feed stays with the release acceptance |
| Failed install on Windows (check 1 of "Checks for the fixes") | deferred |
| `.deb` install and read-only AppImage location (M13 check 6) | deferred |
| M15: open an export in the owner's own mRemoteNG and log in to a real Windows host over RDP | deferred (roadmap block "Open manual checks (owner)") |
| Earlier open checks: M7, M8 and M10 (same block), M13 check 4 on macOS and Linux, the unverified items of "v0.3.1 result", the fork pull request check of M11 row 73 | deferred |

### File panel on macOS and Linux (M16)

Asked at the start of M17 (2026-11-30), so that a defect can still be fixed before the release.

**Result (2026-11-30, owner): passed** on macOS and Linux (the AppImage; "each platform passed"), asked with the steps, installers and the added points below. No result per step was sent and nothing was independently verified. The Refresh key point (row 151) applies only to a keyboard that has one and was not reported on.

**Installers:** release dry run [46450559460](https://github.com/benjo-code/fernjo/actions/runs/46450559460) of commit `c493a1f`, which holds every fix of this review, kept until 2026-12-07 (download on the run page, or `gh run download 46450559460 -p 'installers-*'`). It replaces the installers of runs 46388758942 and 46417903615 named earlier. The files still carry the version number 0.4.0. They are unsigned, like a release.

**Start it with a scratch data folder.** Quit any running fernjo first (a second start only wakes the running one). Do not tick "Unlock automatically on this device" in this run (it would write a real keychain item).

- macOS (`installers-macos-x64` for an Intel Mac, `installers-macos-arm64` for Apple Silicon), in the folder of the download:

  ```bash
  tar -xzf fernjo_0.4.0_*.app.tar.gz
  xattr -dr com.apple.quarantine fernjo.app
  FERNJO_DATA_DIR="$HOME/fernjo-m17" ./fernjo.app/Contents/MacOS/fernjo
  ```

- Linux (`installers-linux`):

  ```bash
  chmod +x fernjo_*.AppImage
  FERNJO_DATA_DIR="$HOME/fernjo-m17" ./fernjo_0.4.0_amd64.AppImage
  ```

**Steps** (from the roadmap block "Open manual checks (owner)"; use made-up files only, and a real SSH server):

1. Open an SSH tab, press "Files" (also Ctrl+Shift+E, Cmd+E on macOS, with the terminal focused); the panel opens at the home folder. Open folders, Up, a breadcrumb step, a typed path, Refresh, F5 and Ctrl+R in the list (the app must not reload). Also press F5 and Ctrl+R in the connection tree, while renaming a node, in Settings and with nothing focused (no reload), Ctrl+R in the terminal (the shell's history search), and Ctrl+Shift+R (Cmd+R on macOS) in a focused terminal (no reload).
2. Upload files and a folder with "Upload…"; download a file and a folder into an empty local folder and compare checksums on both ends (`sha256sum`, `shasum -a 256`, `Get-FileHash`). Upload and download the same file again and answer the question (Skip, Replace). New folder, rename, delete (with a folder).
3. Cancel a large upload and a large download: no `.fernjo-part` stays on either side. Type in the terminal during a transfer. Close the tab with a running transfer (it asks), quit the app during one, disconnect the network during one (an error, no frozen panel).
4. Drag a file and a folder from the file manager (Explorer, Finder, Dolphin or Files) onto the panel: they upload into the shown folder. Drop onto the terminal, the sidebar and just beside the panel: nothing happens. Drop position, which only this check can prove on macOS and Linux: drop close to each edge of the panel, inside and outside, also after resizing the panel and on a screen with another scale factor; on Windows also at 150 % display scale.
5. The panel at 900x600 and 1280x800 in light and dark; a folder with several thousand entries scrolls and selects smoothly (measured in headless Chromium only). On macOS the delete key goes up in the list; Delete is in the context menu (or fn+Delete).

With the fixes, also look at:

- **Linux (step 4, the proof of row 110):** a file dragged from the file manager still uploads. The fix refuses drags that started in the app; if a drag from Dolphin or Files is refused under Wayland, that is a defect.
- **Overwrite question (row 113):** it takes no answer for 0.7 s after it appears, and keys typed on without a pause answer nothing.
- **Delete (row 112):** deleting a folder with subfolders works and reports nothing.
- **Right-click (row 132):** on an empty area no menu opens; in a text field and on selected text a menu with cut, copy or paste still does, and none of those menus offers "Reload" (if one does, that is a defect).
- **File dialogs (row 119):** the upload and download dialogs say what they do and name the connection (macOS shows this as a line in the dialog).
- **Names and path (rows 120, 121, 127):** a file name with two spaces shows both; the delete and rename dialogs of a very long name keep their buttons in the window; deep in a long path the current folder stays visible.
- **Refresh key (row 151):** only if the keyboard has one: pressing it reloads nothing.
- **Linux, menu question (row 150):** put a copy of the AppImage into a folder named `100%s` and start it with scratch folders instead of `FERNJO_DATA_DIR` (which switches the question off): `XDG_CONFIG_HOME="$HOME/fernjo-m17/config" XDG_DATA_HOME="$HOME/fernjo-m17/share" "$HOME/fernjo-m17/100%s/fernjo_0.4.0_amd64.AppImage"`. The question shows the path as it is. Answer "Not now". Do not set up sync or tick "Unlock automatically on this device" in this run either.

Report the result per platform. Afterwards delete the scratch folder `$HOME/fernjo-m17`.

## v0.5.0 update run

**This is a rehearsal with rebuilt versions, not an update of the released v0.4.0.** Both sides are local debug builds that trust the published **test** key and ask a feed on your own machine: the tag `v0.4.0`, rebuilt, updates to the candidate `c08d413`, numbered 0.5.0 on that machine only. It shows that the v0.4.0 update code installs this candidate. It does not show the released binary, the real key or GitHub; those stay with the release acceptance.

Such a build accepts any update signed with a key whose private half is public: never hand it to anyone else, and remove it afterwards (see "Clean up"). A platform is run or deferred.

### Build the pair

On the machine that runs the check, in the repository root (Git Bash on Windows, a terminal elsewhere). Needed on macOS: `xcode-select --install`, rustup, Node 22.12 or later, `npm install -g pnpm@12.21.0`; on CachyOS also `sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool`. The Windows pair is already built on the development machine (folder `update-run` next to the repository): copy that folder to the Windows machine, or build it there with these steps.

| Machine | `<bundle>` | Built file below `target/debug/bundle/` | `<FILE>` in the feed | `<KEY>` |
|---|---|---|---|---|
| Windows | `nsis` | `nsis/fernjo_<version>_x64-setup.exe` | `fernjo_0.5.0_x64-setup.exe` | `windows-x86_64` |
| macOS, Intel | `app` | `macos/fernjo.app` | `fernjo_0.5.0_x64.app.tar.gz` | `darwin-x86_64` |
| macOS, Apple Silicon | `app` | `macos/fernjo.app` | `fernjo_0.5.0_aarch64.app.tar.gz` | `darwin-aarch64` |
| Linux | `appimage` | `appimage/fernjo_<version>_amd64.AppImage` | `fernjo_0.5.0_amd64.AppImage` | `linux-x86_64` |

```bash
git fetch origin --tags
git worktree add --detach ../fernjo-v040 v0.4.0
git worktree add --detach ../fernjo-cand c08d413
mkdir -p ../update-run/old ../update-run/feed
FEED="$(cd ../update-run/feed && pwd)"
# the old version, unchanged
(cd ../fernjo-v040 && pnpm install --frozen-lockfile && pnpm tauri build --debug --config tools/update-test.conf.json --bundles <bundle>)
cp -R "../fernjo-v040/target/debug/bundle/<built file>" ../update-run/old/
# the candidate, numbered 0.5.0 here and never committed
cd ../fernjo-cand
sed -i.bak 's/^version = "0\.4\.0"/version = "0.5.0"/' Cargo.toml && rm Cargo.toml.bak
git diff Cargo.toml            # exactly one changed line
pnpm install --frozen-lockfile && pnpm tauri build --debug --config tools/update-test.conf.json --bundles <bundle>
cp "target/debug/bundle/<built file>" "$FEED/<FILE>"
# macOS instead of the line above:
#   COPYFILE_DISABLE=1 tar -C target/debug/bundle/macos -czf "$FEED/<FILE>" fernjo.app
env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
  node node_modules/@tauri-apps/cli/tauri.js signer sign \
  -f src-tauri/tests/fixtures/update-test-key/test-only.privkey -p "" --app-version 0.5.0 "$FEED/<FILE>"
node -e 'const fs=require("fs");const [dir,key,file]=process.argv.slice(1);fs.writeFileSync(`${dir}/latest.json`,JSON.stringify({version:"0.5.0",notes:"Update test",platforms:{[key]:{signature:fs.readFileSync(`${dir}/${file}.sig`,"utf8"),url:`http://127.0.0.1:8765/${file}`}}},null,2))' "$FEED" <KEY> <FILE>
```

If the AppImage build fails on CachyOS, run both builds again with `NO_STRIP=true` in front; if that fails too, say so and the pair is built in the Linux build container on the development machine.

**Windows pair (2026-11-30, development machine):** built with these steps as written, in `d:\VS-Code\update-run`; the main checkout stayed unchanged. SHA-256: `old/fernjo_0.4.0_x64-setup.exe` `75d56bb1611e92dcab129d7a091aac2d05f04dde52d4276dcb3b2a82e908f373`, `feed/fernjo_0.5.0_x64-setup.exe` `f26af8563a2bae3c04d17b9c0e1f1c6771112b7cd44922738e60a93c42435453`. `cargo run -p fernjo-core --example verify_update_signature -- tools/update-test.conf.json <setup> <setup>.sig --app-version 0.5.0` printed `signature ok`; with `--app-version 0.4.0`, and with `src-tauri/tauri.conf.json` (the release key), it exits 1. Neither build was installed or run.

### Before

1. Quit fernjo.
2. If the machine holds fernjo data, copy it somewhere safe: the data folder (`%APPDATA%\fernjo`, `~/Library/Application Support/fernjo` or `~/.config/fernjo`, and the folder chosen in Settings if there is one) and the device folder (`%LOCALAPPDATA%\fernjo-device`, `~/Library/Application Support/fernjo-device` or `~/.local/share/fernjo-device`). On Linux also copy `~/.local/share/applications/fernjo.desktop` if it exists.
3. Note the SHA-256 of `connections.json`, `vault.fernjo`, `settings.json` and, on Linux, that menu entry (`Get-FileHash`, `shasum -a 256`, `sha256sum`).
4. **Turn the network off.** The feed is local, and sync cannot rewrite the files.

### Run

1. Serve the feed, on this machine only: in the folder `update-run/feed`, in a second terminal (stop it later with Ctrl+C):

   ```bash
   node -e 'const http=require("http"),fs=require("fs"),path=require("path");http.createServer((q,s)=>{console.log(q.method,q.url);fs.readFile(path.basename(q.url.split("?")[0]),(e,d)=>{if(e){s.writeHead(404);return s.end()}s.writeHead(200,{"Content-Length":d.length});s.end(d)})}).listen(8765,"127.0.0.1")'
   ```

2. Start the old build from `update-run/old` **without** `FERNJO_DATA_DIR`. Windows: run its setup (it replaces the installed fernjo). macOS: start `fernjo.app` from that writable folder. Linux: `chmod +x` and start the AppImage from that writable folder; it asks to add itself to the application menu: answer **"Not now", never "Add"** (that would point your real menu entry at a test build).
3. Settings, "Updates" shows 0.4.0. "Check now" (or wait a minute) offers 0.5.0 with the notes "Update test". On Linux the button is "Update and restart", not the release page. Look at the update window, the progress bar and the marker in the sidebar, in light and dark at about 1280x800.
4. "Update and restart".

**Expected:** the server logs one request for `latest.json` per check and one for the file; the app closes; the new version starts and shows 0.5.0; the hashes are unchanged (change no setting); Windows asks for no administrator rights; no SmartScreen or Gatekeeper warning.

**With a session connected** (a repeat from a fresh copy of the old build; only possible with an SSH server on the same machine, because the network is off): connect, "Check now", let the download finish. Expected: no dialog opens by itself; "Restart to update" asks "Install update?"; "Keep open" leaves the download ready.

### macOS only: forged drop (row 110)

After the update, before the clean up, with the network on again and the server stopped. Quit fernjo and start the 0.5.0 test build with a scratch folder: `FERNJO_DATA_DIR="$HOME/fernjo-m17" <folder>/fernjo.app/Contents/MacOS/fernjo`.

1. Connect to a real SSH server, open "Files" in a folder made for this check.
2. Control: drag a made-up file from Finder onto the panel. It uploads.
3. Open the web inspector (right-click in a text field, "Inspect Element", or Safari's Develop menu) and run in its console:

   ```js
   const d = document.createElement("div");
   d.textContent = "DRAG ME";
   d.draggable = true;
   d.style.cssText = "position:fixed;left:40px;top:200px;z-index:999;padding:30px;background:red;color:white";
   d.addEventListener("dragstart", (e) => e.dataTransfer.setData("text/uri-list", "file:///etc/hosts"));
   document.addEventListener("dragenter", (e) => e.preventDefault());
   document.addEventListener("dragover", (e) => e.preventDefault());
   document.body.append(d);
   ```

4. Drag the red box onto the file panel. **If a file `hosts` is uploaded, macOS is affected** (a finding). If nothing is uploaded, it is not.
5. Delete the folder on the server.

### Clean up

1. Stop the server. Quit every test build and delete it.
2. After a repeat with an SSH session, copy `known_hosts` (data folder) and `known_hosts.confirmed` (device folder) back from the backup, **before the network goes on**.
3. Windows: install the released v0.4.0 from the GitHub release page and compare the setup's SHA-256 with that release's `SHA256SUMS`. macOS and Linux: use the released app again; on Linux check that the hash of the menu entry is unchanged.
4. Turn the network on. The released app's "Check now" answers without an error (a test build left behind would fail with the server stopped).
5. Delete `$HOME/fernjo-m17` if you made it. `git worktree remove --force ../fernjo-cand`, the same for `../fernjo-v040`, and delete `../update-run`.

**Report per platform:** passed or failed for each expectation, the server's log lines, or "deferred".

### Results (2026-11-30)

**Reported by the owner: passed on each platform** ("each platform passed") for the pair of candidate `c08d413` named by the steps, on the Windows gaming PC, the MacBook and the CachyOS laptop (the machines named in the question). Asked back: the repeat with an SSH session connected was run and passed, and on all three machines the test builds are removed, the released v0.4.0 is back and its "Check now" answers without an error. Not sent: server log lines, hashes, operating system versions, the Mac's architecture and how each pair was built; nothing was independently verified.

| Platform | Update run | With a session connected | Clean up |
|---|---|---|---|
| Windows | passed | passed | done |
| macOS | passed | passed | done |
| Linux (AppImage) | passed | passed | done |

**macOS forged drop (row 110):** passed, that is nothing was uploaded. The owner's "each platform passed" was read as including this check, and the owner was told so before it was recorded. No console output or screenshot was sent.

This was the rehearsal described above. The released binary, the real signing key and GitHub in an update stay unverified until the v0.5.0 release acceptance.

## v0.5.0 readiness

Date 2026-11-30. Branch `feature/m17-security-gate-v0.5.0`, pull request #80 to `dev`. Evidence taken at `f061bfe`. Product code is unchanged since `c493a1f`; the candidate of the update run, `c08d413`, differs from `f061bfe` only in documents and in the test file of row 153. Only documents change after `f061bfe`. This section prepares the release and does not perform it.

### Reusable checklist

- **Step 1, version and metadata:** not bumped here. `bash tools/check-release-version.sh v0.5.0` exits 1 and names `Cargo.toml`, `package.json`, `compose.yaml` and `fernjo-hub.container`, which all say `0.4.0` (expected before the release branch); `Cargo.lock` holds `0.4.0` for the nine fernjo packages. `cargo metadata --locked` and `pnpm install --frozen-lockfile` succeed, `LICENSE-MIT` and `LICENSE-APACHE` exist, and the generated `THIRD-PARTY-NOTICES.md` (551,689 bytes, naming `russh-sftp`) is in the `.deb` and both macOS tarballs of dry run 46495846208 (the setup and the dmg files were not unpacked).
- **Step 2, documentation:** `README.md` (features, "Files", privacy; the shortcut table against `ui/src/lib/shortcuts.ts`) and `SECURITY.md` (two new entries under "What matters most", the limits of the file panel and of the export) were brought in line; `[Unreleased]` was rewritten and names milestones 14.1, 15, 16 and 17; `CLAUDE.md` records the lasting facts; the issue templates are unchanged since v0.4.0; the roadmap check is valid.
- **Step 3, build and test evidence:** the table below.
- **Step 4, security review:** "v0.5.0 security review" above (five independent reviewers and `/security-review`, rows 109 to 153). 0 open code-scanning alerts on the pull request; 1 open Dependabot alert (`glib`, accepted since M0); gitleaks over the history clean.
- **Step 8, no build paths:** "Check the binary for build paths" and the installer smoke tests passed in all four app builds of dry run 46495846208.
- **Final review of the branch** (a fresh reviewer over `a0fa0d3..c493a1f`): nothing Critical; three Important points, all in the steps of the update run and in the plan, fixed; so were its smaller points on the backup of the owner's data, the version check, a name in `Docs/DECISIONS.md` and the evidence of row 110. Not changed: the module comment of `drag_origin.rs` gives a reason for Windows that nobody checked; `import_commands.rs` still answers "the chosen file is not a local file", not a sentence; the file panel counts the report lines about a file replaced through a link and about special bits as problems ("Done, 1 problem").

### Commands (at `f061bfe`)

| Command | Where | Result |
|---|---|---|
| `cargo build --workspace` | Windows dev machine, native | exit 0 |
| `cargo test --workspace` with the SSH test container | Windows dev machine, native | exit 0: 1741 passed, 0 failed, 3 ignored |
| `cargo fmt --all --check` | Windows dev machine | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | Windows dev machine | exit 0 |
| `cargo clippy -p fernjo-app --lib --bins -- -D warnings` | Windows dev machine | exit 0 |
| `cargo deny check` (cargo-deny 0.22.0) | Windows dev machine | `advisories ok, bans ok, licenses ok, sources ok` |
| `pnpm test` | Windows dev machine | 71 files, 1041 tests passed |
| `pnpm lint` | Windows dev machine | 297 files, 0 errors, 0 warnings |
| `pnpm audit --prod` | Windows dev machine | no known vulnerabilities |
| `bash tools/check-workflows.sh` | Git Bash on the dev machine | exit 0 |
| `bash tools/test-release-scripts.sh` | Git Bash on the dev machine | 164/164 passed (one further check skips there: `chmod 000` has no effect) |
| `dotnet run tools/roadmap.cs -- check` | Windows dev machine | valid and up to date |
| gitleaks 8.30.1 `detect` | container | 118 commits scanned, no leaks |
| CI run 46495846168 and roadmap run 46495846249 | GitHub | all jobs pass: `rust` (with the SSH container) 1783 passed, 3 ignored; `rust (windows)` 1741 passed, 3 ignored; `ui` 1041 tests; `tauri-build`, `cargo-deny`, `workflows`, `roadmap` |
| CodeQL on the pull request, run 46495846259 | GitHub | `actions`, `javascript-typescript`, `rust` pass, 0 open alerts |
| `release.yml` dry run, 46495846208 (pull request) | GitHub | four app builds with smoke tests and both hub image builds pass; sign, verify, publish and image push skipped |

### Known gaps

| Gap | Disposition |
|---|---|
| The update of an installed, released v0.4.0 with the real feed, the real key and GitHub | Ran with v0.5.0 on 2026-12-03 (owner report "everything is fine on the platforms", without details; see "v0.5.0 result"). Before that: never run; the rehearsal (rebuilt versions, test key, local feed) passed on all three platforms |
| The updater of v0.5.0 itself: its install step now waits up to 2 s for file transfers (M16) | Tested (`the_install_waits_for_transfers_and_refuses_a_close_meanwhile`); the rehearsal ran the updater of v0.4.0, so this step first runs when v0.5.0 updates itself |
| The owner checks of 2026-11-30 (update run, file panel on macOS and Linux, forged drop) | Owner reports without log lines, hashes or results per step; not independently verified |
| A real keyboard's Refresh key (row 151) | Unverified: held back in tests and for a posted key on Windows |
| A drop of a drag the app started (row 110) | Refused on Linux only (not re-run in the built app after `d3d40a0`). On macOS the owner's check uploaded nothing, without a protection of fernjo's own; Windows unchecked. Needs script running in the page |
| What the fixes of rows 112, 113 and 114 leave open | Accepted by the owner 2026-11-30 (`Docs/DECISIONS.md`) |
| Accepted findings: rows 116, 117, 123, 124, 126, 128 to 131, 133, 135 to 138, 140, 141, 143, 144, 146 to 149 and 152, and what 115 and 120 leave | Accepted by the owner 2026-11-30 |
| The three points of the final review that were not changed (above) | Not changed; none loses data or weakens a protection |
| Failed install on Windows; `.deb` install and read-only AppImage location (M13 check 6) | Deferred by the owner. The `.deb` and read-only cases are also in the release acceptance |
| M15: an export opened in the owner's own mRemoteNG and a login to a real Windows host from it | Deferred by the owner; checked against mRemoteNG 1.76.20 on 2026-11-28 by Claude at the owner's request |
| Older owner checks: M7, M8, M10, M13 check 4 on macOS and Linux, the unverified items of "v0.3.1 result", the fork pull request check of M11 row 73 | Deferred by the owner |
| Open checks of M2 to M6 and M9 in the roadmap blocks "Open manual checks (owner)" (for M9 among them the Linux keychain item and a sync run from Linux) | Older than the milestones of this release and not asked again; still open there |
| Tests on macOS | None: CI tests on Linux and Windows; macOS code is compiled by the release builds |
| Performance for v0.5.0 | Not measured (none recorded for v0.4.0 either) |
| Earlier accepted items: quit from the Dock, log out and shutdown on macOS (rest of row 105), administrators can bypass the signing environment, unsigned installers, the `glib` alert, rows accepted in earlier reviews | Accepted |
| Dependabot pull requests #76 to #79 | Held by the owner until after v0.5.0 |

### For the release run

- Branch `release/v0.5.0` from `dev`: bump `Cargo.toml` (`[workspace.package] version`, then commit the refreshed `Cargo.lock`), `package.json`, `crates/fernjo-hub/deploy/compose.yaml` and `fernjo-hub.container`; turn `[Unreleased]` into `[0.5.0]` with the date, naming milestones 14.1, 15, 16 and 17; `bash tools/check-release-version.sh v0.5.0`; the release pull request runs its own dry run.
- In the same branch, update what speaks of v0.4.0 as the latest version: `README.md` (status line, "Not part of v0.4.0" on the file panel and the export) and `SECURITY.md` ("not part of v0.4.0", twice).
- Before publishing, have an installed released v0.4.0 ready on each platform and a copy of its data. After publishing, run the acceptance of release `0.5.0` in the roadmap: it offers the update, installs it through the window and leaves the data untouched; a `.deb` install and a read-only AppImage location offer the release page.
- Do not use the version number of a rejected release again: its signed files are downloadable once `sign` has run. A hotfix of an older line is published with `--latest=false`. If re-running `sign` fails on its earlier artifact, dispatch the workflow on the tag.
- Take up Dependabot pull requests #76 to #79 after the release.

### Verdict

| Area | Verdict |
|---|---|
| Security review | Go: no High; the six Mediums (rows 109 to 114) fixed and read a second time, what they leave open accepted; every Low fixed or accepted |
| Update path | Go: the pinned key and endpoint, the webview capability and the release workflow are unchanged since v0.4.0, which signed and published with them; the rehearsal passed on Windows, macOS and Linux. The first real update is verified only after publishing |
| Installers | Go: dry run builds, smoke tests and build path check pass on all four platforms |
| Documentation | Go |
| Performance | Not measured (known gap); no acceptance criterion of v0.5.0 depends on it |
| Repository settings | Go (read back 2026-11-30): `release-signing` with a required reviewer, the tag policy `v*` and both secrets, no repository secret; immutable releases on; the `release tags` ruleset active; `rust (windows)` required on `main` and `dev` |
| Owner checks | Run and passed on 2026-11-30: the file panel on macOS and Linux, the forged drop on macOS, the update run on all three. The others are deferred by the owner (known gaps) |
| **Overall** | **Go** for releasing v0.5.0 with the known gaps above, on the owner's instruction. An update of the released v0.4.0 has never run |

## v0.5.0 result

Date 2026-12-03. Branch `release/v0.5.0` from `dev` (`dded1e7`); plan `Docs/superpowers/plans/2026-12-03-release-v0.5.0.md` (no design document of its own: the requirements are "v0.5.0 readiness" above, `CLAUDE.md` "Releases" and the release entry in `Docs/roadmap.json`). The commands ran on the planning commit `9660f3f` plus the release edits: version `0.5.0` in `Cargo.toml` (with the nine fernjo packages in `Cargo.lock`), `package.json` and both hub deploy files, `[0.5.0]` in `CHANGELOG.md`, the status and the "not part of v0.4.0" notes in `README.md` and `SECURITY.md`, the hub tag in `Docs/hub.md`, and release `0.5.0` done in the roadmap. The gate commands below ran before the release; the "Release run" section after the verdict table records what happened when it was tagged, signed, published and updated to.

| Command | Where | Result |
|---|---|---|
| `bash tools/check-release-version.sh v0.5.0` | Windows dev machine | exit 0, "version 0.5.0 matches Cargo.toml, package.json, compose.yaml and fernjo-hub.container" |
| `cargo fmt --all --check` | Windows dev machine, native | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Windows dev machine | exit 0 |
| `cargo clippy -p fernjo-app --lib --bins --locked -- -D warnings` | Windows dev machine | exit 0 |
| `cargo build --workspace --locked` | Windows dev machine | exit 0 |
| `cargo test --workspace --locked` with the SSH test container | Windows dev machine | exit 0: 1741 passed, 0 failed, 3 ignored (56 result lines; the same numbers as the readiness run) |
| `pnpm install --frozen-lockfile` | Windows dev machine | exit 0 |
| `pnpm test` | Windows dev machine | 71 files, 1041 tests passed |
| `pnpm lint` | Windows dev machine | 297 files, 0 errors, 0 warnings |
| `pnpm audit --prod` | Windows dev machine | no known vulnerabilities |
| `cargo deny check` | Windows dev machine | `advisories ok, bans ok, licenses ok, sources ok` |
| `bash tools/check-workflows.sh` | Git Bash on the dev machine | exit 0 |
| `bash tools/test-release-scripts.sh` | Git Bash on the dev machine | 164/164 passed (one further check skips there: `chmod 000` has no effect) |
| `dotnet run tools/roadmap.cs -- check` | Windows dev machine | valid and up to date |
| gitleaks 8.30.1 `detect` | container | 79 commits scanned, no leaks |

Not run here: the RDP tests that need a host (they skip without `FERNJO_TEST_RDP_ADDR`, also in CI) and the Unix-only Rust code (CI job `rust`). The SSH container was started with `tools/ssh-test-server.sh` for the test run and removed afterwards (`docker ps` shows no container).

**Delta check.** Since the evidence of "v0.5.0 readiness" (`a1663cd`, pull request #80) the branch differs only by the planning commit and by the release edits above, and `dev` carries one further change from pull request #81: `tools/ssh-test-server.sh` (the test server's anonymous volume; no installer or app file contains it). No code file changed. Open code-scanning alerts: 0. Open Dependabot alerts: one, `glib` (GHSA-wrw7-89jp-8q8g, accepted since M0). `Cargo.lock` differs from `dev` by the nine `version = "0.4.0"` to `"0.5.0"` lines and by one dependency: `pin-project-lite` 0.2.17 to 0.2.19 (`git diff` treats the file as binary, use `--text`). **Why:** the first run of the release pull request (#82) failed in `cargo-deny` because 0.2.17 had been yanked from crates.io after the last green run of `dev` (2026-11-30); `deny.toml` denies yanked crates. The owner chose the lockfile bump on the release branch (2026-12-03). It was the only dependency change (`cargo update -p pin-project-lite`; used by `axum` in the hub and through `zbus` by the keychain and single-instance code). After it `cargo deny check`, `cargo fmt --all --check`, both `clippy` runs, `cargo build --workspace --locked` and `cargo test --workspace --locked` (again 1741 passed, 0 failed, 3 ignored, with the SSH container) ran green on the new lockfile; the table above shows the numbers of that second run, which are the same as the first. The update rehearsal of "v0.5.0 update run" ran with 0.2.17; the CI builds of the release pull request and its smoke tests cover 0.2.19. The feed notes read from `CHANGELOG.md` (`sectionNotes` of `tools/write-latest-json.mjs`) are 1746 bytes, under the 16 KiB cap.

**Known gaps.** The table of "v0.5.0 readiness" stands unchanged; Dependabot pull requests #76 to #79 stay held by the owner until after the release (open: #76, #77, #78, #79).

| Area | Verdict |
|---|---|
| Gate commands | Go: all green, test counts equal to the readiness run |
| Delta since the readiness evidence | Go: documents, version files, deploy files and one test helper |
| Signing, publication, assets, attestations, hub image | Go: see "Release run" below |
| Update of an installed, released v0.4.0 (real feed, real key, GitHub) | Passed on the owner's report, without details: see "Release run" below |

### Release run

Pull request #82 (`release/v0.5.0` to `main`, dry run of the release workflow: run 47107128444) was merged with a merge commit, `9d5c02c`. Tag `v0.5.0` points at that commit, and the draft release was created right after the push. Release run `47112964020` (2026-12-03) ended `success`; the owner approved the `release-signing` deployment. The release was published with 13 assets. Pull request #83 merged `main` back into `dev` (merge commit `6c46f1c`).

| Check | Result |
|---|---|
| Assets | 13 files: the five installers, the two macOS `.app.tar.gz` archives, the four `.sig` files, `latest.json` and `SHA256SUMS` |
| SHA-256 | 12 of 12 downloaded files match `SHA256SUMS` |
| `latest.json` | The published file is identical to the one the workflow wrote, and the real feed URL answers 200 |
| Update signatures | The four `.sig` files verify against the shipped public key with `verify_update_signature`; a control with a changed byte fails |
| Build provenance | `gh attestation verify` passed on 12 of 12 attested files with `--repo`, `--signer-workflow` and `--source-ref refs/tags/v0.5.0`; a control with a wrong source ref fails |
| Hub image | `ghcr.io/benjo-code/fernjo-hub` `0.5.0`, `0.5` and `latest` share one digest (amd64 and arm64), attested; `tools/smoke-hub-image.sh` passed against the pulled image |
| Update from an installed, released v0.4.0 | Owner, 2026-12-03: "everything is fine on the platforms". Not itemised: the owner did not report per platform, did not report the three file hashes (`connections.json`, `vault.fernjo`, `settings.json`) and did not report the `.deb` and read-only AppImage cases, which the owner had already deferred. Not independently verified |

The first real update therefore ran on the owner's machines with the real feed, the real key and GitHub. What the report does not show stays open: the hash comparison, the `.deb` and read-only AppImage cases and the look in light and dark. The install step of v0.5.0 itself (its wait of up to 2 s for file transfers, M16) first runs when v0.5.0 updates to a later release, because this update ran with the updater of v0.4.0.

## v0.1.0 security review

Review date: 2026-11-18 (Windows 11; CI dry-run installers of run `44205574554`, PR #10). The checks of Steps 1-4 ran on `target/release/fernjo.exe` built from commit `1bc2762` (built after the last commit that touched `src-tauri`, `crates` or `ui`). The fix commits of this review (`64aa818`, `6648cff`, `5791506`) and the later import fixes (`36c3be0`, `de2a615`, `c809677`) post-date that binary; the real-app checks were not repeated on a rebuild, so they say nothing about those changes (the code fixes have their own tests). Every check below records its command, its result and the date. Real-app checks ran with a scratch `FERNJO_DATA_DIR`; the owner's real data folder was not read, printed or modified, and "Unlock automatically on this device" was never ticked.

### Findings

| # | area | finding | severity | decision | fixed in |
|---|------|---------|----------|----------|----------|
| 1 | Data at rest | On Unix `connections.json`, `settings.json`, `vault.fernjo`, `known_hosts` and their `.bak` copies were created through `File::create`/`create_dir_all`, i.e. with the default umask (usually 0644 / 0755): other local users could read host names, user names and the encrypted vault. Found by reading `write_atomic` (core), the vault writer and the `known_hosts` writer; not run on a Unix machine (none available). | Medium | Fixed here: mode 0600 on creation (and on the `.bak`), 0700 for a folder fernjo creates, Windows ACLs unchanged; unix-only test per crate. The core and vault tests were type-checked for `x86_64-unknown-linux-gnu` but not run (no Linux host); the `fernjo-ssh` one could not even be cross-checked (needs a C cross compiler). **Closed for Linux by CI run `44225065911` at `8c986c4`** (earlier at `5265b2f`: `44218999770`; the three Unix-mode tests passed in the `rust` job); **macOS still open:** `cargo test -p fernjo-core -p fernjo-vault -p fernjo-ssh --lib` on a Mac. | 64aa818 |
| 2 | SSH crypto | russh's default host key list ends with plain `ssh-rsa` (RSA over SHA-1), which OpenSSH stopped offering in 8.8 (confirmed against the local OpenSSH 10.3 defaults, `ssh -G localhost`). It was offered on first contact with a host. A failing unit test showed the list before the fix. | Medium | Fixed here: removed in `client_config`. Two tests guard the policy (`2440ef5`): `client_config_offers_exactly_the_reviewed_algorithms` asserts the exact kex, cipher, MAC, host key and compression lists (an extra algorithm, even a strong one, makes it fail: shown with a scratch change, reverted), and `client_config_offers_no_weak_algorithms` is an independent deny-list. Servers that only have a SHA-1 RSA host key now fail to connect, like with a current `ssh`. The live-server tests were not rerun (docker daemon not running): **closed by CI run `44225065911` at `8c986c4`** (earlier at `5265b2f`: `44218999770`; the `rust` job started the container and ran the live-server tests; locally: `eval "$(tools/ssh-test-server.sh start)"; cargo test -p fernjo-ssh; tools/ssh-test-server.sh stop`). | 6648cff (tests 2440ef5) |
| 3 | Supply chain | `deny.toml` still carried the time-boxed ignore `RUSTSEC-2023-0071` (RSA Marvin attack) although `cargo update -p russh` resolves to russh 0.65.2 and `rsa` 0.10.0, which is not affected. | Low | Fixed here: lockfile updated (russh 0.65.2, rsa 0.10.0, ssh-key 0.7.0-rc.12, pkcs1 0.8.0), ignore removed; `cargo deny check`, `cargo test --workspace --locked` and clippy green. | 5791506 |
| 4 | Webview | The main webview can be navigated to a remote origin from the page (`location.href = 'http://127.0.0.1:8099/'` loaded a page from a test server). The remote page gets `window.__TAURI_INTERNALS__`, but every command (`list_tree`, `vault_status`, `get_data_folder`) was refused with "not allowed by ACL", because `capabilities/default.json` has no `remote` section. No IPC reaches remote content, so this is not the Medium of the brief. | Low | Owner decision 2026-11-18: fix before v0.1.0. **Fixed, with a residual risk (reduced, not closed):** an `on_navigation` guard (`src-tauri/src/nav_guard.rs`) refuses any navigation of the main webview away from the platform's own app origin (`http(s)://tauri.localhost` on Windows, `tauri://localhost` on macOS and Linux, the dev server only in debug builds), so a remote page no longer loads in the window and never gets the IPC bridge. It does not stop everything: WebView2 still sends ONE blind GET request for a cancelled top-level GET navigation (the response is discarded, nothing is rendered), so script that already runs in the page could still leak data in a URL that way. CSP `connect-src` blocks `fetch`, not navigation. Tests: the allow rules and an adversarial URL table in `nav_guard.rs`; the three platform tests of `2f3765a`. Not run in a real app on macOS or Linux (owner check below). | `7e667f2`, `2f3765a` (platform split), `679c02c` (docs) |
| 5 | Network | A process of the WebView2 runtime (`msedgewebview2.exe`, command line `--type=utility`, found by mapping `Get-NetTCPConnection`'s `OwningProcess` to `Win32_Process`), not fernjo.exe, opens one HTTPS connection to `150.171.27.11:443` about 60 s after start; seen in all three runs (first at the 60 s sample, then at 61 s and, with the flag below, at 62 s). Who owns the address: reverse DNS gave nothing (`[System.Net.Dns]::GetHostEntry`), but the ARIN registry entry (`curl -s https://rdap.arin.net/registry/ip/150.171.27.11`, run again on 2026-11-18) names the block `150.171.0.0 - 150.171.255.255`, netname `MSFT`, Microsoft Corporation. That shows who owns the address, not what the request is for: the purpose is **not verified**. The only mitigation tried, `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--disable-background-networking`, did not stop it; nothing else was tried. fernjo.exe itself made no remote connection. | Low | Accepted and described honestly in the privacy statement (see Step 4); backlog (entered in Task 11): find out what the connection is and whether a WebView2 setting turns it off. | - |
| 6 | Release binary | The CI-built binaries embed the builder's cargo-registry paths in panic locations (`C:\Users\runneradmin\.cargo\registry\...` 580 times in the Windows exe, `/home/runner/.cargo/...` in the Linux binary, `/Users/runner/.cargo/...` in both macOS binaries). Neither the owner's account name nor `VS-Code` occurs in any installer. The local binary does contain the owner's account name in the same way, but local builds are not distributed. | Low | Accepted; backlog (entered in Task 11): `RUSTFLAGS=--remap-path-prefix` in the release workflow if the paths should disappear. | - |
| 7 | Supply chain | Open Dependabot alerts (2): `glib` 0.18.5 (GHSA-wrw7-89jp-8q8g, = `RUSTSEC-2024-0429`, Linux only, via Tauri's GTK3 stack, fix is glib >= 0.20 which Tauri 2 does not allow) and `minimatch` 10.2.6 (GHSA-g3hv-75wg-m249, npm, development dependency of typescript-eslint, `pnpm audit --prod` is clean). | Low | glib: known gap, recorded since M0 in `Docs/DECISIONS.md`; revisit when Tauri leaves GTK3. minimatch: dev-only, take the update when typescript-eslint moves (backlog, entered in Task 11). | - |
| 8 | Repository | The required status checks of `main` and `dev` (`roadmap`, `rust`, `ui`, `tauri-build`, `cargo-deny`) do not include `workflows` (added in M6), nor the release dry-run builds. | Low | Done 2026-11-18: `workflows` added to the required checks of `main` and `dev` by the controller with the owner's authorisation (a GitHub setting, not changed by the review itself). | - |

#### Independent review (Step 9)

Scope: three reviewers (opus, fresh, given the code and not these conclusions) read `crates/fernjo-vault`, `crates/fernjo-ssh` (host-key path) and `crates/fernjo-import` with `src-tauri/src/import_commands.rs`, read-only, probes in a scratch folder; their reports are `security-review-vault.md`, `security-review-ssh.md` and `security-review-import.md` in `.superpowers/sdd/2026-11-17-milestone-06-packaging-release-readiness/`. Findings below were checked against the code by reading (vault M1, M3 and ssh L1 re-read for this table); the reviewers' timings and probe results are theirs and were not rerun here. The reviewers' two zero-High results: no authentication bypass, no nonce reuse, no header downgrade, no panic on malformed input and no secret in `Debug`/logs in the vault; no path where a credential is sent before the host key is accepted, and no path where an error, timeout or closed UI yields "trust" in the SSH host-key code. What each found sound is in the "Checked and found sound" sections of the reports (vault: AEAD/KDF use, nonces, AAD binding, key hierarchy, parsing, KDF bounds, secret types, keychain, save guard, atomic write; ssh: signature verified before the handler runs, authentication strictly after the handshake, every error path rejects, UI prompts fail closed, hostile `known_hosts` forms never match, channel and terminal surface; import: DTD refused, nesting and node caps, PBKDF2 work budget, no unchecked slice or cast, backup container authenticated and bounded, restore rollback, no path from the webview, no `@html`). Their severities are the reviewers' unless a ruling is noted. `/security-review` on the full milestone diff (`git diff dev...HEAD`) is still to be run by the controller: rows from it go below as 21 onwards.

| # | area | finding | severity | decision | fixed in |
|---|------|---------|----------|----------|----------|
| 9 | Import (mRemoteNG) | A small hostile `confCons.xml` hangs the importer: roxmltree is quadratic in the attributes of one element and roughly cubic in nested `xmlns` declarations (reviewer: 100 000 attributes 21 s, 300 000 attributes 215 s, 5 000 nested namespaces in 200 KB 55 s, and effectively unbounded beyond that); no cancel for a running parse. Reviewer: High; controller ruling: Medium (a denial of service by a file the user chose, vault and tree untouched). | Medium | Fixed here: the reader refuses XML with too many attributes per element or namespace declarations before roxmltree runs. | 36c3be0 |
| 10 | Import (mRemoteNG) | Names are copied into every report line, folder trail and inherited-credential clone, so cost is name length x node count (reviewer: a 16 MB name with 10 000 children 40.6 s, up to about 50 min at 100 000 nodes with decryptable passwords). Reviewer: High; ruling: Medium, same reason. | Medium | Fixed here: attribute strings are cut at read time (name, user, domain 256 characters, description 4096, protocol 64, a host over 256 dropped, a password attribute over 16 KiB not decrypted), the mapper shows at most 200 characters of a name and shares the credential folder name as `Rc<str>`. | de2a615 |
| 11 | Core / import | `MAX_TREE_DEPTH` was enforced only in `graft` and `replace_tree`, so a legal depth-60 import or restore plus a few hand-made folders could push `connections.json` and its `.bak` past the loader's JSON recursion limit and make the whole store unloadable (reviewer: from depth 63 the main file, at depth 64 the `.bak` too; data inaccessible until a hand edit). Reviewer: Medium; ruling: High (data loss). | High | Fixed here: `Tree::insert` and `move_node` refuse a result deeper than the limit with `too_deep`, and `Store::mutate` never saves a mutation that deepens the tree past it. | c809677 |
| 12 | Vault | `Vault::open`, `unlock` and `unlock_with_key` read the whole `vault.fernjo` with `fs::read` and no size cap (re-read: lines `fs::read(path)` in `vault.rs`); `build` opens it at every start, so a planted or synced multi-GB file with a valid prefix stalls or fails every start without a password, and the vault becomes `Unusable`. Reviewer reading only, not run with a multi-GB file. | Medium | Fixed: every whole-file read of `vault.fernjo` goes through `read_capped` (64 MiB, length checked and the read itself bounded); an over-size file is `Unusable` and never overwritten. | `e68eb21` |
| 13 | SSH | The host string is not validated before it becomes a `known_hosts` host field (`connect_plan::resolve` only trims and refuses empty; the mRemoteNG import also only trims). Reviewer's probe: `add("evil,victim.corp", 22, K)` makes `check("victim.corp", 22, K)` return `Known`; a newline in the host writes an extra line. Needs a resolvable name and the user's accept click, so Low. | Low | Fixed: `validate_host` allow-list inside `host_port` (used by `check`, `stored_algorithms`, `add`, `replace`) and checked in `Session::connect` and `connect_plan::resolve` before any traffic; error code `invalid_host`. | `034bd99` |
| 14 | Vault | No rollback protection: `vault.fernjo.bak` or any older valid file copied over `vault.fernjo` is accepted without a warning, also by keychain auto-unlock (reviewer's probe: deleted entry came back, rotated credentials reverted, entries added later lost at the next save). Needs write access to the data folder (sync, another device). Fix options: an authenticated generation counter remembered outside the folder, or state the limit in the format doc. | Medium | Owner decision 2026-11-18: fix before v0.1.0. **Fixed, with limits (reduced, not closed):** the vault body carries a generation counter and each device remembers the highest one it opened in `vault-marks.json` in its device-local folder; an older file is refused after the master password proved genuine (`rolled_back`), the keychain auto-unlock never accepts it and keeps the item, and the user may choose "Open the older vault", which re-stamps the file at once. A golden v1 fixture proves that an existing vault (no generation field) opens untouched and is first rewritten by the first save. Does **not** cover: the first open on a new device or after the device folder is lost; two histories that reach the same generation (an equal-generation divergence is not detected); a device folder inside a synced tree; someone who holds the master password or the device files; mixed builds (an older build's save drops the counter, so a device running both gets repeated prompts until all devices run this build). Backlog: equal-generation divergence. `Docs/vault-format.md` and `SECURITY.md` state the limits. | `e74dfc0` (golden fixture), `d099af9`, `05478ea`, `a837694` (refuse an older-vault unlock while a restart is pending), `61fc003` (limits documented), `e47866c` (UI hint); device folder `577fe36`, `f14276c`, `19f4bbf` |
| 15 | Vault | `try_auto_unlock` deletes the keychain item on any `tampered` result (re-read in `keystore.rs`), and `open_body` maps every AEAD or JSON failure to `tampered`, so a half-synced, bit-flipped or planted file with the right vault id silently switches off "unlock automatically" (reviewer's probe: item gone). The key is not disclosed; convenience and surprise only. Fix idea: keep the item and report a mismatch until the password unlock proves the file genuine. | Medium | Owner decision 2026-11-18: fix before v0.1.0. **Fixed:** auto-unlock never deletes the keychain item (the item holds the vault's constant data key, and the vault id is random per vault); a `tampered` result gives `KeyNotAccepted`, and the unlock note says why it did not work (`key_not_accepted`, `unavailable`, `rolled_back`; a keychain read error is `keychain_unavailable`, which shows no line because users who never opted in would see it at every start on machines without a keychain service; the field stays in the status). Unticking the option still removes the item. Tests in `keystore_tests.rs` and the UI tests. | `bf6d7e3`, `db6ba51`, `f46f557`, `20dd056` (no line for `keychain_unavailable`) |
| 16 | SSH / data folder | `known_hosts` and `connections.json` have no integrity protection while the data folder is meant to be synced: a writer of the sync folder can repoint a connection that has a stored credential at an attacker host and append that host's key to `known_hosts`, so the next connect shows no prompt and the credential goes to the attacker. Same trust model as OpenSSH's `~/.ssh/known_hosts`, but easier to reach here. | Medium | Owner decision 2026-11-18 (replaces the earlier "not fixed"): fix before v0.1.0, as a per-device confirmation. **Fixed, with limits (reduced, not closed):** a key that is in the synced `known_hosts` but that this device has not confirmed itself stops the connect before authentication (no credential is sent) and asks once ("Confirm and connect", "Connect once", "Cancel"); confirmations live in `known_hosts.confirmed` in the device-local folder, outside the synced folder. Each existing `known_hosts` host asks once per device after the update, on purpose. What it protects: a writer of the synced folder who adds a new host/key pair. What it does **not** protect: a device folder inside a synced tree; repointing a connection to a host this device already confirmed (same key, no prompt); the first use of a new device; a user who confirms without checking; someone who can also write the device files; `connections.json` itself has no integrity protection. No device folder determinable: confirmations live in memory (once per run); folder known but unwritable: the host asks on every connect, a connect never fails because of it. | `bb98e1e`, `776af2c`, `598cb8c`, `b75d131`, `c09a115`, `f193b6b`; device folder `577fe36`, `f14276c`, `19f4bbf` |
| 17 | Vault | Lows: attacker-chosen KDF cost accepted at load (1 GiB, 20 passes, 16 lanes: about 15 s per unlock attempt, reviewer's probe) and the same bound for backups (16.7 s); temp file name fixed and followed through symlinks, no `create_new`, no directory fsync (the permission part is fixed in 64aa818); Windows keychain item uses "Enterprise" persistence by default (credential roaming); secret residue in freed buffers (`normalise`, `save`, plain `[u8; 32]` copies, argon2 matrix); `change_password` never upgrades the KDF cost; header re-encoded from parsed fields (a latent trap when `CURRENT_VERSION` becomes 2); public `Secret` derives `Serialize`. | Low | Backlog (entered in Task 11). | - |
| 18 | SSH | Lows: `replace` removes only the first matching entry of a line, so a hand-edited `h,H` line leaves the old key trusted; a key of another algorithm for a stored host reads as "new host" (unreachable in the session path because only stored algorithms are offered, but a legitimate key-type rotation fails with a generic protocol error); `@revoked` lines ignored (documented limitation); `known_hosts` writes use a fixed temp name, no `create_new` and no cross-session lock (lost update or a failed rename, all fail safe); server keyboard-interactive text and prompt count unbounded in the UI (rendered as text, spoofing only); secrets copied into plain `String`s for the wire; no host key re-check on re-key (russh); Windows agent pipe squatting (same as OpenSSH for Windows). The reviewer's remaining item, plain `ssh-rsa` on first contact, is finding 2 and already fixed. | Low | Backlog (entered in Task 11). | - |
| 19 | Import / backup | Lows: unbounded attacker strings returned to the webview in error messages and in backup `createdAt`/`app` (a hostile file can freeze the webview; the backup case needs the backup password); the export-target guard covers only `state.data_dir` (not `config_dir` or a pending data folder; the user picks the path in a native dialog); imported names, hosts and descriptions of the JSON and backup paths are not validated for control characters or length (the mRemoteNG path got length caps in de2a615, the others were not re-checked after it); `import_apply` holds the pending lock across the disk work while the page-load hook takes it on the UI thread (a reload during a slow save freezes the window); residual unzeroised non-secret copies. Accepted by design (reviewer, not counted): a backup replaces the tree and vault entries, so a hostile backup whose password the victim knows can swap in attacker hosts; the confirmation names counts only. | Low | Backlog (entered in Task 11). | - |
| 20 | Review process | `/security-review` of the milestone diff (`git diff dev...HEAD`, 2026-11-18, opus reviewer, read-only, after the fix waves at `d20e193`): no high-confidence vulnerability newly introduced by this milestone. Examined: release workflow and CI policy scripts (tag, inputs and matrix values only through `env:`, `contents: write` only in `publish`, pinned actions), smoke and verify scripts (refuse outside `GITHUB_ACTIONS`), notices generator (`execFileSync`, no untrusted input), performance scripts (scratch data dir, not bundled), bundle config (CSP and capabilities unchanged, per-user NSIS, no updater), `validate_host` and the `known_hosts` writer (no bypass found), the SSH host key algorithm list (only narrowed), vault size cap, Unix file modes, theme setting (enum only, whitelist in the UI), import limits (DTD still refused, scan errs toward counting more), tree depth. It was a single reading pass; the independent crate reviews above remain the deeper check of vault, SSH and import. | - | No new finding. | - |

### Checks (command, result, date 2026-11-18)

**Step 1 - Secrets**

- `cargo test -p fernjo-app --lib -- no_response_contains_a_secret command_table_covers_every_tauri_command`: 2 passed. No finding.
- `rg -n "println!|eprintln!|dbg!|tracing::|log::" crates src-tauri/src` (Grep tool, same pattern): hits only in `crates/fernjo-core/examples/generate_tree.rs`, `crates/fernjo-vault/src/vault.rs` (an `#[ignore]` timing test that prints durations), `crates/fernjo-ssh/tests/**` and `src-tauri/src/sessions/tests.rs` (skip messages), plus `tauri_plugin_dialog::` which only matches because it ends in `log::`. Each hit read. No finding.
- `rg -n "localStorage|sessionStorage" ui/src -g '!*.test.ts'`: `store.svelte.ts` (the set of expanded folder ids under `STORAGE_KEY`) and `theme.svelte.ts` (the theme name under `THEME_KEY`). View state only. No finding.
- `rg "@html" ui/src`: empty. No finding.
- Real app (release binary, scratch `FERNJO_DATA_DIR`, DevTools port): vault created, a password entry and a private-key entry (with passphrase) created with made-up sentinel secrets (`SENTINEL-VAULTPW-...`, `SENTINEL-SSHPW-...`, `SENTINEL-KEYBODY-...`, `SENTINEL-PASSPHRASE-...`), a connection bound to each, `open_session` run twice (both ended with "Could not connect to the host.", see OPEN), `reveal_credential` called, the vault locked, the page reloaded and the vault password typed into the real unlock dialog with `Input.insertText` and Enter. Window closed, then a byte search (ASCII and UTF-16LE) of the prefix `SENTINEL-` and each sentinel's suffix: scratch data folder (4 files, 1662 bytes) 0 matches; `%LOCALAPPDATA%\io.github.benjo-code.fernjo` (785 files, 117,020,309 bytes) 0 matches. Positive control: the connection name `sentinel-conn` is found in `connections.json` and `connections.json.bak` and not in the WebView2 folder. The username of a credential does not appear in `connections.json` either. No finding.

**Step 2 - Webview and IPC surface**

- `src-tauri/capabilities/default.json`: `"permissions": ["core:default"]`, window `main` only. No finding.
- From the page (`Runtime.evaluate`, release binary): `plugin:dialog|open`, `plugin:opener|open_url`, `plugin:opener|reveal_item_in_dir`, `plugin:fs|read_file` and `plugin:shell|open` all refused ("not allowed by ACL"). `open_external_url` refused `file:`, `javascript:`, `data:`, `\\server\share\x`, `//server/share`, `http://` and `http:` with `invalid_url`. No finding.
- `check_external_url` tests: `open_external_url_accepts_only_http_and_https` covered `file:`, `javascript:`, `data:`, host-less `http:` and now also UNC paths (added here, commit 216679b).
- Served CSP of the release binary (`Network.responseReceived` on a reload): `img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'sha256-x3TDFUPE0pD8bvCROrBBzM23ZqLo7rRFMpX7Kj/yTYU='; connect-src ipc: http://ipc.localhost; default-src 'self'`. The four directives of `tauri.conf.json` are unchanged; Tauri adds the `script-src` hash for its own inline script. A `fetch(location.href)` from the page failed with "Failed to fetch", so the CSP is enforced. No finding.
- Navigation guard: see finding 4 (possible, but no IPC for the remote page) (fixed later, see finding 4).

**Step 3 - Release-binary hygiene**

- Byte search of `target/release/fernjo.exe` (ASCII and UTF-16LE): `FERNJO_DIALOG_FILE` 0, `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 0, `remote-debugging-port` 0 (`FERNJO_DATA_DIR` is present, by design). No finding.
- DevTools in the release binary: `tauri` has no `devtools` feature in `src-tauri/Cargo.toml`; a release binary started without the environment variable has nothing on port 9222 (`Get-NetTCPConnection -LocalPort 9222 -State Listen` empty). They are reachable with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=...`, as used for these checks. Accepted: whoever can set the environment of the process already runs code as the user. Recorded, no finding.
- Installers of the dry run (`gh run download 44205574554`, extracted with 7-Zip into a scratch folder, never run): in `fernjo.exe` (NSIS payload), `usr/bin/fernjo` of the deb and the AppImage and `Contents/MacOS/fernjo` of both dmgs, the strings `benja`, `TiefSee` and `VS-Code` do not occur (the one `benja` in the AppImage is "benjamin@webkit.org" in a bundled WebKit copyright file). The runner's home appears as described in finding 6. The THIRD-PARTY-NOTICES resource is in all five installers. No finding beyond 6.

**Step 4 - Network behaviour**

- `cargo tree -e normal --workspace --target all`: `reqwest` 0.13.5 (with `hyper` 1.12.0 and `hyper-util` 0.1.21) is pulled in only by the `tauri` crate (`cargo tree -i reqwest`); no fernjo crate depends on `reqwest`, `ureq`, `hyper` or an updater (`grep` over `Cargo.toml` files and sources: none). The only URL literal in fernjo's own sources (Rust, TypeScript, Svelte) is `http://x/` in a doc comment.
- Release binary idle, started without the debugging variable, `Get-NetTCPConnection` over `fernjo.exe` and all descendants every 2 s for 150 s (and 20 s samples to 60 s in a first run): no connection other than loopback until about 60 s, then the single WebView2 connection of finding 5 (in all three runs, one of them with `--disable-background-networking`). Therefore the literal "loopback only for 60 s" condition does not hold for the WebView2 runtime; it holds for fernjo.exe.
- At the time of this review: no update check and no telemetry in fernjo's code (the update check came with M13, see "M13 automatic updates" below; `tauri_conf.rs` now pins exactly the one update endpoint and key).
- Proposed privacy statement (all three conditions do not hold literally, so the wording is limited to what was verified; for the controller or Task 10 to put into the README):

  > fernjo's own code makes no network connections except the SSH sessions you open. It has no update check (at the time of v0.1.0; the update check is described in the README since M13), no telemetry and no analytics. Your connections, settings and encrypted vault stay in your data folder on your computer. The window itself is drawn by your operating system's web view (WebView2 on Windows, WebKit on macOS and Linux), a separate component that makes background connections of its own: on Windows we saw one HTTPS connection from the WebView2 runtime about a minute after start, to an address registered to Microsoft, and have not found a way to disable it. macOS and Linux were not checked.

**Step 5 - Data at rest**

- Read `write_atomic` (`crates/fernjo-core/src/persist.rs`, used for `connections.json` and `settings.json`), `write_atomic` in `crates/fernjo-vault/src/vault.rs` and in `crates/fernjo-ssh/src/known_hosts.rs`: all used `File::create` and `create_dir_all`, no mode set, `.bak` through `fs::copy` (copies the source mode). Gap confirmed by reading: finding 1, fixed. `write_exact` (exports to a user-chosen path) and the data-folder move (`copy_atomic`, `fs::copy` keeps the source mode) are left alone on purpose. Windows ACL inheritance unchanged.

**Step 6 - SSH crypto policy**

- Offered algorithms read from `russh` 0.65.1/0.65.2 `Preferred::DEFAULT` (`negotiation.rs`) and compared with `ssh -G localhost` (OpenSSH 10.3p1): full list and comparison in `Docs/DECISIONS.md`, "M6 security review: SSH algorithm policy". No SHA-1 key exchange or MAC, no CBC, no 3DES, no group1; plain `ssh-rsa` host key was offered: finding 2, fixed.

**Step 7 - Supply chain**

- `cargo deny check`: `advisories ok, bans ok, licenses ok, sources ok` before and after the update; `cargo deny check advisories` lists no unused ignore.
- `pnpm audit --prod`: "No known vulnerabilities found".
- Ignore review against `Cargo.lock`: `RUSTSEC-2023-0071` removed (finding 3); `RUSTSEC-2024-0370` (proc-macro-error), `-2026-0370/0371/0372` (zvariant, zbus_names, zvariant_derive) and `-2026-0543` (chrono, via russh-util) still match crates in the lockfile and keep their reasons.
- `pnpm install --frozen-lockfile`: "Lockfile is up to date". `cargo build --workspace --locked`, `cargo test --workspace --locked` (all green, live-SSH tests skipped without the container) and `cargo clippy --workspace --all-targets --locked -- -D warnings`: green after the update.
- `gh api repos/benjo-code/fernjo/dependabot/alerts --jq '[.[]|select(.state=="open")]|length'`: 2 (finding 7).
- `gh api --paginate "repos/benjo-code/fernjo/code-scanning/alerts?per_page=100" --jq '.[].state' | sort | uniq -c` (GET only, run again 2026-11-18 after the first run had read only the first page of 100): **103 alerts, all `dismissed`**, and the same call with `&state=open` returns 0 (also with `&ref=refs/heads/dev`, `refs/heads/main`, the feature branch and `refs/pull/10/merge` in the first run). By rule: 98 `rust/hard-coded-cryptographic-value` (95 dismissed as "used in tests", 3 as "false positive": zero-initialised buffers overwritten by `getrandom` or by the parsed vault header) and 5 `rust/cleartext-logging` (all "used in tests"). Nothing for the owner to dismiss at that time. Later the same day four more alerts (106-109, test literals in new tests on `refs/pull/10/merge`) appeared and were dismissed by the controller on the owner's instruction, so the total is 107 and none is open.

**Step 8 - Pipeline and repository**

- `bash tools/check-workflows.sh`: exit 0.
- `grep -rn "secrets\." .github/workflows`: no match (only `github.token` is used, in the publish job).
- Re-read with the `gh api` commands of M0's evidence (GET only): branch protection of `main` and `dev` returns `[["roadmap","rust","ui","tauri-build","cargo-deny"],false,false,true]` for both (as in M0, but see finding 8); repository `public`, `secret_scanning` enabled, `secret_scanning_push_protection` enabled, `dependabot_security_updates` enabled; private vulnerability reporting `true`; fork-PR approval `all_external_contributors`; default workflow permissions `read`, cannot approve PR reviews; no self-hosted runners registered (`total_count` 0). Same as M0.
- `release.yml` read again: the tag and `inputs.tag` reach shells only through `env:` (`TAG`), matrix values are static, `ref:` and `concurrency.group` use the event values outside any shell, `pull_request` runs with `contents: read` and no secrets, `contents: write` only in `publish`. No finding.
- History scan: not run with gitleaks at that time (run later, see Step 3 update and gap 9: clean). A substitute, weaker check: `git grep` over all 31 revisions (`git rev-list --all`) for private-key headers and the token shapes `ghp_`, `github_pat_`, `AKIA`, `xox*-`, `AIza` found nothing.

### Open items

- gitleaks over the whole history: **closed 2026-11-18** (`no leaks found` over 87 commits with `.gitleaks.toml`, gap 9; the fixture was confirmed as test data by the owner on 2026-11-18). Original entry: not run. Tool not installed, the Docker daemon was not running here (`docker version` could not reach the engine), and installing the CLI with `go install` was refused by the permission system. Verify with `docker run --rm -v "<repo>:/repo:ro" ghcr.io/gitleaks/gitleaks:v8.30.1 detect --source /repo --redact --no-banner` (expected `no leaks found`; tag as used in M0, confirm it exists first) or the local CLI `gitleaks detect --redact`.
- The sentinel check of Step 1: **closed 2026-11-18** against the container on a binary of `6bf5edb` (gap 10, Step 3 update: real authentication attempts, 0 matches). Original entry: it did not reach a real SSH authentication (no reachable SSH server: the Docker daemon was not running). The connect plan resolved the secrets and the connection failed at TCP connect. Verify with `eval "$(tools/ssh-test-server.sh start)"`, a connection to `FERNJO_TEST_SSH_ADDR` with a sentinel password credential (wrong password, auth fails after the secret was used) and the same byte search; stop with `tools/ssh-test-server.sh stop`.
- Unix file-mode tests (finding 1): closed for Linux by CI run `44225065911` (`8c986c4`); still open on macOS, command in the table.
- SSH integration tests against the container after the russh update and the host key change (finding 2/3): closed by CI run `44225065911` (`8c986c4`; Linux container job, `FERNJO_TEST_SSH_ADDR` set).
- Linux and macOS network behaviour (privacy statement): not checked.
