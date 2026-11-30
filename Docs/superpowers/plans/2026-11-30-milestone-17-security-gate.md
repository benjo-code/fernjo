# Milestone 17: Security check and release readiness for v0.5.0 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Check everything since v0.4.0 independently, fix what is found, rehearse the first update and write a go or no-go verdict for v0.5.0 without performing the release.

**Architecture:** The unreliable release script test is fixed first, then the threat model and an early owner request (Tasks 1 and 2). Then five independent reviews and the scans (Tasks 3 and 4), triage, fixes and one owner batch (Tasks 5 to 7), the update run with rebuilt versions (Task 8) and the gate (Task 9).

**Tech Stack:** Rust 1.100.0 workspace, Tauri 2, `russh-sftp` =4.0.0, Svelte 5 + TypeScript, vitest, pnpm 12.21.0, Node 22.12 or later, bash for `tools/`, GitHub Actions.

**Spec:** [Docs/superpowers/specs/2026-11-30-m17-security-gate-v0.5.0-design.md](../specs/2026-11-30-m17-security-gate-v0.5.0-design.md). Executors read both. Branch: `feature/m17-security-gate-v0.5.0` (already created from `dev`).

## Global Constraints

- No release: no version bump in a commit, no release branch, no tag, no PR to `main`.
- The real signing key and its password never reach this machine, a file in the repository, a log, a reply or a shell history.
- Secrets stay in Rust. This milestone plans no new `#[tauri::command]`; a fix that adds one follows the three-places rule.
- Never weaken a check, the workflow policy or the environment protection, skip a test, add a `deny.toml` ignore to get green, or unset `CI` to make tests skip.
- No workflow names `tools/update-test.conf.json`; a build made with it is never published or handed to anyone else.
- The Dependabot pull requests #76 to #79 are held until after v0.5.0; a security alert that appears during M17 reopens this for that dependency. Only the owner merges Dependabot pull requests; CodeQL alerts are dismissed only on the owner's word.
- **No Low is fixed without asking** (known or new); the flaky test of Task 1 is the one exception. High and Medium are fixed.
- A finding that affects an already released version is raised to the owner before its description is pushed (the repository is public).
- Evidence says where each command ran (native Windows, container, CI) and never claims more than was run. A real-app check by the builder is evidence, not an owner check.
- `cargo` below runs natively on the development machine with its own `CARGO_TARGET_DIR`. If a native binary is blocked, use `MSYS_NO_PATHCONV=1 docker run --rm -v "d:/VS-Code/fernjo:/src" -v fernjo-target:/target -v fernjo-cargo:/opt/cargo/registry -v fernjo-rustup:/opt/rustup fernjo-dev bash -c "cd /src && export CARGO_TARGET_DIR=/target CARGO_HOME=/opt/cargo && cargo <args>"`.
- Working files live in `.superpowers/sdd/2026-11-30-milestone-17-security-gate/` (gitignored), called **`WORK/`** below.
- Conventional Commits without attribution lines; stage files by name; check `git show --stat HEAD` after each commit.
- Stop rules (spec): a High that cannot be fixed; a fix that would change the pinned key or endpoint, a file format or a wire contract, or need the workflow policy or environment protection loosened; a finding that contradicts an owner decision in the spec; a dependency change that needs a new ignore; a defect in v0.4.0's own updater; a finding that affects a released version.

## Review Focus

1. The owner's real data during the update run or the SFTP check: backed up and compared, sync kept from rewriting it, the SFTP check on a scratch folder with the installed app closed (Task 2 Step 5, Task 8 Step 3).
2. A test build left installed, which accepts anything signed with a published key: the cleanup ends with the released v0.4.0, verified by hash and by a check against the real feed (Task 8 Step 3).
3. The local 0.5.0 version number reaching a commit: the final head still says 0.4.0 (Task 9 Step 3).
4. A fix after the update run that touches the updater, packaging, startup or a file format, so the recorded run no longer holds (Task 9 Step 3).
5. Evidence that is older than the head it is claimed for: only documents may differ between the gate head and the merged head (Task 9 Step 6).

---

### Task 1: The release script checks no longer fail at random

**Files:**
- Modify: `tools/test-release-scripts.sh`, `Docs/roadmap.json` + `Docs/ROADMAP.md` (status `in-progress`)

**Interfaces:**
- Produces: the rule "no pipe from `job_block` or from `printf '%s\n' "$var"` into another command"; readers take a here-string, for example `grep -Fxq '    needs: sign' <<<"$(job_block verify-signatures)"`.

- [ ] **Step 1: Record the baseline.** Copy the script to the untracked `tools/.m17-probe.sh` (it finds the repository relative to itself), replace the body of `job_block` in the copy with `:`, run it and save the sorted `FAIL` names to `WORK/empty-block-before.txt`.
- [ ] **Step 2: Write the failing tests**, after the last `release.yml` assertion:

```bash
# A reader that stops early kills the writer with SIGPIPE, and pipefail then fails the check.
checks_survive_a_large_job_block() {
  local release_yml="$tmp/large-release.yml" i
  {
    printf 'jobs:\n  publish:\n    needs:\n      - build\n      - hub-image\n      - verify-signatures\n    runs-on: ubuntu-latest\n'
    for ((i = 0; i < 4000; i++)); do printf '      # %064d\n' "$i"; done
  } >"$release_yml"
  publish_waits_for_the_hub_image
}
assert_true release_checks_survive_a_large_job_block checks_survive_a_large_job_block
assert_true release_checks_do_not_pipe_from_a_block checks_do_not_pipe_from_a_block
```

  `checks_do_not_pipe_from_a_block` greps `"${BASH_SOURCE[0]}"` and fails when a non-comment line pipes (`|`, not `||`) the output of `job_block …` or of `printf '%s\n' "$var"`. Build its pattern from parts so the line does not match itself.
- [ ] **Step 3: Run** `bash tools/test-release-scripts.sh` → both new tests FAIL. If the large-block test passes in Git Bash, run the script in the `fernjo-dev` container (CI's platform); it must fail there before the fix. Record where it failed.
- [ ] **Step 4: Rewrite** every offending line to the here-string form, including the negated `! … | grep -vq` and `! … | grep -qE` checks (there an early reader gives a false pass).
- [ ] **Step 5: Run** the script → all passed. Repeat Step 1 with a fresh copy of the new script into `WORK/empty-block-after.txt`; `diff` of the two lists shows no name that failed before and passes now (the new tests aside). Delete the probe.
- [ ] **Step 6: Mutation check** (temporary, not committed): remove `- hub-image` from `publish`'s `needs` in `release.yml` → `release_publish_waits_for_the_hub_image` FAILS; `git checkout -- .github/workflows/release.yml`.
- [ ] **Step 7: Roadmap** status `in-progress`, tick the flaky-test task with its evidence, `dotnet run tools/roadmap.cs -- generate` and `-- check`.
- [ ] **Step 8: Commit** `test(release): feed job checks from here-strings so they cannot fail on a closed pipe`.

### Task 2: Threat model, known items and the owner's early check

**Files:**
- Modify: `Docs/DECISIONS.md` (new entry on top), `Docs/release-checklist.md` (new section "v0.5.0 owner checks")
- Create: `WORK/known-items.md`

- [ ] **Step 1: Read** "M11 threat model", "M14 threat model", the M15 and M16 entries of `Docs/DECISIONS.md`, both design specs and the wire contract at the top of `src-tauri/src/sftp_commands.rs`.
- [ ] **Step 2: Write** "2026-11-30 – M17 threat model" (spec section 1). Assets: the export file with and without passwords, the master password, vault entries read for an export, imported files, SFTP names, listings and contents, local files read and written, drag and drop, the delete, rename, upload and download commands, `russh-sftp`. Adversaries: hostile or compromised server, hostile imported file, other process on the device, other program on the server, webview script. Each cell: what it touches or can do, what stops it, accepted or open. Name the trust assumptions. Facts only, no review conclusions.
- [ ] **Step 3: Write `WORK/known-items.md`**, one line per item with its disposition and no reasoning: every item of spec section 4 (each leftover as its own line, marked "goes to M17 triage"; row 98 "backlog"; the M15 importer question "owner decision pending"); the `glib` alert and unsigned installers "accepted"; and "rows marked accepted in the earlier security reviews" by reference.
- [ ] **Step 4: Commit** `docs(m17): threat model for v0.5.0`. Push (`git push -u origin feature/m17-security-gate-v0.5.0`) and open a draft PR: `gh pr create --draft --base dev --title "chore: security check and readiness for v0.5.0 (M17)"`. The PR changes `tools/`, so `release.yml` runs as a dry run: `gh pr checks <pr> --watch` → all jobs pass, `sign`, `verify-signatures`, `publish` skipped. Record the run id.
- [ ] **Step 5: Write the SFTP check** into "v0.5.0 owner checks" and send it to the owner now, without waiting for the result:
  - Installers: the artifacts `installers-*` of that run (`gh run download <id> -p 'installers-*' -D WORK/installers`), kept 7 days.
  - Quit any running fernjo first (a second start only wakes the running one), and use a scratch data folder.
  - macOS: `xattr -dr com.apple.quarantine fernjo.app`, then `FERNJO_DATA_DIR="$HOME/fernjo-m17" ./fernjo.app/Contents/MacOS/fernjo`.
  - Linux: `chmod +x fernjo_*.AppImage`, then `FERNJO_DATA_DIR="$HOME/fernjo-m17" ./fernjo_0.4.0_amd64.AppImage`.
  - The numbered steps 1 to 5 of the M16 entry in the roadmap block "Open manual checks (owner)", copied verbatim; made-up files only; result per platform.
  - Afterwards delete the scratch folder.
- [ ] **Step 6: Commit** `docs(m17): early owner check of the file panel`, push.

### Task 3: Five independent reviews

**Files:**
- Create: `WORK/review-1-sftp-server.md`, `review-2-sftp-local.md`, `review-3-app.md`, `review-4-mremoteng.md`, `review-5-webview.md`, `WORK/files-<n>.txt`

| # | Area | Files (pathspecs of the diff `v0.4.0..HEAD`) | Questions |
|---|---|---|---|
| 1 | SFTP against a hostile server | `crates/fernjo-ssh/src/sftp/{channel,client,delete,error,mod,path,sever,window}.rs`, `sftp/channel/`, `src/{lib,session}.rs`, `crates/fernjo-ssh/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `tests/sftp_{channel,listing,memory,ops,server}.rs`, `tests/sftp_support/`, `tests/sftp_ssh_server/`; the `russh-sftp` 4.0.0 source | Names, listings and replies from a hostile server; memory and time bounds; remote delete and links; can a bad server freeze the terminal or the app; the new dependencies |
| 2 | SFTP local files | `sftp/{download,upload,target,source,local,walk,job}.rs`, `tests/sftp_{download,upload}.rs` | A server name on its way to disk; links; overwrite questions and what an answer covers; part files; another process on the device or the server |
| 3 | App side | `src-tauri/src/{sessions.rs,sftp_commands.rs,file_drop.rs,lib.rs,state.rs,updater.rs,vault_commands.rs}`, `src-tauri/src/{sessions,sftp_commands,updater}/`, `src-tauri/Cargo.toml` | No local path from the webview; what a webview script can make these commands do; lifetime of transfers; close, quit, restart and install paths; the no-secret guard |
| 4 | mRemoteNG export and import | `crates/fernjo-import/`, `src-tauri/src/{import_commands.rs,vault_commands.rs}`, `tools/mremoteng-vectors.cs`, `ui/src/lib/import*`, `ui/src/lib/components/Import*` | What a file with passwords leaks; master password handling; export target; escaping of hostile names; the importer changes of M15; limits |
| 5 | Web view and AppImage entry | `ui/`, `src-tauri/src/app_menu.rs`; unchanged context: `src-tauri/tauri.conf.json`, `src-tauri/capabilities/` | Names shown as text; dialogs and what a held key or a pop-up can confirm; reload keys; what a script can reach; CSP and capability; what the AppImage entry writes below the home folder |

- [ ] **Step 1: Check coverage.** Write each row's file list to `WORK/files-<n>.txt` (`git diff --name-only v0.4.0..HEAD -- <pathspecs>`), then `git diff --name-only v0.4.0..HEAD -- . ':(exclude)Docs' ':(exclude)*.md' | sort | comm -23 - <(sort -u WORK/files-*.txt)` → only `tools/test-release-scripts.sh` (changed by Task 1, proven there). Add any other file to a list, or record why not.
- [ ] **Step 2: Write one brief per reviewer**, holding only: the "M17 threat model" entry, `WORK/known-items.md` (do not re-report; do report if worse than recorded), the severity scale verbatim — "High = secret disclosure, code execution, authentication or signature bypass, or data loss reachable by an adversary of the threat model; Medium = denial of service or integrity loss needing an unusual position, or a missing defence layer; Low = hardening, or needs local write access or a user mistake" —, its row, and the rules: read-only on the repository, probes only in its own scratchpad folder (own `CARGO_TARGET_DIR` there), no GitHub write, report to its own file. Per finding: title, severity, file and function, concrete failure scenario, how it was verified (probe or source reading), suggested fix, whether v0.4.0 has it too; then what was checked and found sound.
- [ ] **Step 3: Dispatch** five fresh subagents in parallel on the most capable model available. No brief contains another's findings or an expected conclusion.
- [ ] **Step 4: Check each report** exists, names the files it read and rates each finding; send back one that does not. Append all findings, with the reviewer's rating, to `WORK/findings.md`. A finding in v0.4.0 too: tell the owner before anything describing it is pushed.

### Task 4: Scans, dependency checks and the secrets check

**Files:**
- Modify: `Docs/release-checklist.md` (section "v0.5.0 security review", subsection "Checks")

- [ ] **Step 1: `/security-review`.** First `git fetch origin` and check `git rev-parse origin/HEAD` equals `git rev-parse 'v0.4.0^{commit}'`; run it and record that the reviewed file list matches `git diff --name-only v0.4.0..HEAD`. If the two differ, run it in a scratch clone whose `origin/HEAD` points at `v0.4.0`.
- [ ] **Step 2: Run and record each with its result:** `cargo deny check`; `pnpm audit --prod`; `gh api "repos/benjo-code/fernjo/code-scanning/alerts?state=open"` and the same for `dependabot/alerts`; the PR's CodeQL result; `bash tools/check-workflows.sh`; `MSYS_NO_PATHCONV=1 docker run --rm -v "d:/VS-Code/fernjo:/repo:ro" ghcr.io/gitleaks/gitleaks:v8.30.1 detect --source /repo --config /repo/.gitleaks.toml --redact --no-banner`.
- [ ] **Step 3: Secrets check.** `cargo test -p fernjo-app` passes, `command_table_covers_every_tauri_command`, `no_response_contains_a_secret` and `no_sftp_command_takes_a_local_path` among the results. Each of `sftp_open`, `sftp_navigate`, `sftp_new_folder`, `sftp_rename`, `sftp_delete`, `sftp_download`, `sftp_upload`, `sftp_upload_dropped`, `sftp_cancel`, `sftp_answer`, `sftp_clear_finished` and `export_mremoteng` is in the guard's `table()` or in `APP_HANDLE_EXEMPT` with a reason; for each exempt one, name the plain function in `table()` or the test that covers its responses. Read `sftp_commands.rs`, `sessions/files*`, `import_commands.rs` and the new UI stores for anything secret reaching `connections.json`, `settings.json`, logs, events, sync data, transfer reports, errors or webview storage. A gap is a finding.
- [ ] **Step 4: Commit** `docs(m17): scans, dependency and secrets checks`.

### Task 5: Triage

**Files:**
- Modify: `Docs/release-checklist.md` (section "v0.5.0 security review", subsection "Findings")

- [ ] **Step 1: Collect** `WORK/findings.md`, the `/security-review` result, the check gaps, every item of `WORK/known-items.md` marked for triage, and any SFTP check result that has arrived. Merge duplicates, keeping every source.
- [ ] **Step 2: Confirm** each finding against the code or a probe before ruling; a refuted one is listed as not a defect with the reason.
- [ ] **Step 3: Write the table** (#, area, finding, severity: reviewer and ruling, decision, fixed in), numbering from 109, plus "What the reviewers found sound". Decisions: `fix` (every High and Medium), `owner` (every Low, with "propose fix" or "propose accept" and the remaining risk) or `not a defect`. A stop-rule item is raised now.
- [ ] **Step 4: Commit** `docs(m17): triage of the v0.5.0 security review`, push (after the owner has been told of anything that affects a released version).

### Task 6: Fixes

**Files:** per finding.

Repeat for every row with decision `fix`, one commit per finding:

- [ ] **Step 1: Write the failing test** or recorded check that shows the finding; run it → FAIL for the stated reason.
- [ ] **Step 2: Fix**, with the smallest change that closes the scenario.
- [ ] **Step 3: Run** the test → PASS, then the touched crate's tests (`cargo test -p <crate>`; the whole package for `fernjo-app`), or `pnpm test` and `pnpm lint`.
- [ ] **Step 4: Commit** `fix(<scope>): <what> (M17 review #<row>)`; fill "fixed in" with the commit and test name; add a `Docs/DECISIONS.md` note where a decision is involved and a `CHANGELOG.md` `[Unreleased]` line only when a user can see the change.
- [ ] **Step 5 (High and Medium): Second read** by a fresh subagent that gets the finding and the fix diff, nothing else. Its objections are fixed or ruled on, and recorded in the row.

After the last fix: push, `gh pr checks <pr> --watch` → green. A finding only a real app on one platform can prove counts as fixed once its test passes, and gets an owner check.

### Task 7: The owner batch and the chosen fixes

**Files:**
- Modify: `Docs/release-checklist.md`, `Docs/DECISIONS.md`

- [ ] **Step 1: Send one message** holding, each with what it means and a recommendation: every `owner` row, grouped by recommendation; the "M16: accepted limits of the SFTP file panel"; the M15 importer question (keep an empty, non-inherited user name or domain as a blank setting, or let the folder's value apply as today); the SFTP check results or the request for them; CodeQL dismissals; every owner check still open, each with its command or steps (or the place that holds them): the M15 optional checks, the real-platform proofs from Task 6, and the M13 and older ones deferred at v0.4.0, with "run" or "defer" (the update run is asked for in Task 8); any stop-rule item.
- [ ] **Step 2: Wait.** Nothing is marked accepted, waived or deferred without the owner's answer.
- [ ] **Step 3: Record** the answers: rows updated, `Docs/DECISIONS.md` entry "M17: owner decisions on the security review" with reasons and remaining risks, owner section with results.
- [ ] **Step 4: Fix** every row the owner chose to fix, with Task 6's steps (a fresh second read for High and Medium only). A rejected acceptance is fixed the same way.
- [ ] **Step 5: Commit** `docs(m17): owner decisions on the v0.5.0 review`, push, checks green.

### Task 8: The update run

**Files:**
- Modify: `Docs/release-checklist.md` (section "v0.5.0 update run": the steps below, then the results)

**Interfaces:**
- Consumes: the candidate commit (head after Task 7 with green checks), recorded as `CAND`.

| OS | `<bundle>` | Built file below `target/debug/bundle/` | `FILE` in the feed | `KEY` |
|---|---|---|---|---|
| Windows | `nsis` | `nsis/fernjo_<version>_x64-setup.exe` | `fernjo_0.5.0_x64-setup.exe` | `windows-x86_64` |
| macOS (Intel) | `app` | `macos/fernjo.app` | `fernjo_0.5.0_x64.app.tar.gz` | `darwin-x86_64` |
| Linux | `appimage` | `appimage/fernjo_<version>_amd64.AppImage` | `fernjo_0.5.0_amd64.AppImage` | `linux-x86_64` |

- [ ] **Step 1: Write the build steps** (Git Bash on Windows, a terminal elsewhere, from the repository root). Prerequisites for macOS: `xcode-select --install`, rustup, Node 22.12 or later, `npm install -g pnpm@12.21.0`; for CachyOS additionally `sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool`.

```bash
git fetch origin --tags
git worktree add ../fernjo-v040 v0.4.0
git worktree add --detach ../fernjo-cand <CAND>
mkdir -p ../update-run/old ../update-run/feed
FEED="$(cd ../update-run/feed && pwd)"
# old version, unchanged
(cd ../fernjo-v040 && pnpm install --frozen-lockfile && pnpm tauri build --debug --config tools/update-test.conf.json --bundles <bundle>)
cp -R ../fernjo-v040/target/debug/bundle/<built file> ../update-run/old/
# candidate, numbered 0.5.0 locally, never committed
cd ../fernjo-cand
sed -i.bak 's/^version = "0\.4\.0"/version = "0.5.0"/' Cargo.toml && rm Cargo.toml.bak
git diff Cargo.toml            # exactly one changed line
pnpm install --frozen-lockfile && pnpm tauri build --debug --config tools/update-test.conf.json --bundles <bundle>
cp target/debug/bundle/<built file> "$FEED/"
# macOS instead of the cp above:
#   COPYFILE_DISABLE=1 tar -C target/debug/bundle/macos -czf "$FEED/fernjo_0.5.0_x64.app.tar.gz" fernjo.app
env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
  pnpm tauri signer sign -f src-tauri/tests/fixtures/update-test-key/test-only.privkey -p "" \
  --app-version 0.5.0 "$FEED/<FILE>"
node -e 'const fs=require("fs");const [dir,key,file]=process.argv.slice(1);fs.writeFileSync(`${dir}/latest.json`,JSON.stringify({version:"0.5.0",notes:"Update test",platforms:{[key]:{signature:fs.readFileSync(`${dir}/${file}.sig`,"utf8"),url:`http://127.0.0.1:8765/${file}`}}},null,2))' "$FEED" <KEY> <FILE>
```

  Written with it: the server command (Step 5 of "Update check against a local test feed", run inside the feed folder); for a failing AppImage build, retry with `NO_STRIP=true`, then build both in the `fernjo-dev` container on the development machine (record which was used).
- [ ] **Step 2: Build the Windows pair** on the development machine with those steps. Expected: `old/fernjo_0.4.0_x64-setup.exe`, the setup, `.sig` and `latest.json` in the feed; the main checkout's `git status` is clean. Fix any step that did not work as written.
- [ ] **Step 3: Write the run steps** below the build steps, in a section that opens by saying it is a rehearsal with rebuilt versions and not an update of the released v0.4.0:
  - Before: quit fernjo; copy the data folder (`%APPDATA%\fernjo`, `~/Library/Application Support/fernjo` or `~/.config/fernjo`, and the folder chosen in Settings if there is one) and the device folder (`%LOCALAPPDATA%\fernjo-device`, `~/Library/Application Support/fernjo-device` or `~/.local/share/fernjo-device`) somewhere safe, on Linux also `~/.local/share/applications/fernjo.desktop` if it exists; note the SHA-256 of `connections.json`, `vault.fernjo`, `settings.json` and that entry (`Get-FileHash`, `shasum -a 256`, `sha256sum`). On Linux a test build asks to add itself to the application menu: answer "Not now", never "Add" (that would point the real entry at a test build). Then **turn the network off**: the feed is local, and sync cannot rewrite the files.
  - Start the server, install or start the old build (writable folder on macOS and Linux). Settings, "Updates" shows 0.4.0. "Check now" offers 0.5.0 with the notes "Update test"; "Update and restart".
  - Expected: one request for `latest.json` per check and one for the file; the app closes; the new version starts and shows 0.5.0; the three hashes are unchanged (change no setting); Windows asks for no administrator rights; no SmartScreen or Gatekeeper warning. With an SSH session connected (a repeat from the old build, only possible with a server on the same machine) "Install update?" appears and "Keep open" leaves the download ready.
  - Clean up: stop the server; delete every test build; after a repeat with an SSH session copy `known_hosts` (data folder) and `known_hosts.confirmed` (device folder) back from the backup, before the network goes on; on Linux check that the hash of the menu entry is unchanged; on Windows install the released v0.4.0 from the GitHub release page and compare the setup's SHA-256 with that release's `SHA256SUMS`; on macOS and Linux use the released app again; network on; the released app's "Check now" answers without an error (a test build left behind would fail with the server stopped); `git worktree remove --force ../fernjo-cand`, the same for `../fernjo-v040`; delete `../update-run`.
- [ ] **Step 4: Commit** `docs(m17): steps of the update run`, push, send the owner the steps and stop. A platform is run or deferred by the owner.
- [ ] **Step 5: Record** per platform: date, machine, `CAND`, each expectation passed or failed, server log lines, or "open". A failure is a finding: rate it, then Task 6 or the owner batch. A defect in v0.4.0's own updater is a stop rule. Commit `docs(m17): results of the update run`.

### Task 9: Release-readiness gate

**Files:**
- Modify: `Docs/release-checklist.md` (section "v0.5.0 readiness"), `Docs/roadmap.json` + `Docs/ROADMAP.md`, `CLAUDE.md`, `CHANGELOG.md`, `README.md` and `SECURITY.md` only if they do not match the app

- [ ] **Step 1: Documentation.** `CHANGELOG.md` `[Unreleased]` names M14.1, M15 and M16 and reads short and user-friendly; README (features, install, privacy statement) and `SECURITY.md` are true for the export and the file panel; `CLAUDE.md` records only lasting facts (the here-string rule of Task 1, what the fixes changed). Commit.
- [ ] **Step 2: Gate commands on that head**, each recorded with where it ran and its counts: `cargo build --workspace`, `cargo test --workspace` with the variables of `eval "$(tools/ssh-test-server.sh start)"` (then `tools/ssh-test-server.sh stop`; a container test that cannot run natively is named, with CI job `rust` as its evidence), `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p fernjo-app --lib --bins -- -D warnings`, `cargo deny check`, `pnpm test`, `pnpm lint`, `pnpm audit --prod`, `bash tools/check-workflows.sh`, `bash tools/test-release-scripts.sh`, `dotnet run tools/roadmap.cs -- check`.
- [ ] **Step 3: Consistency checks.** `git diff v0.4.0..HEAD -- Cargo.toml package.json crates/fernjo-hub/deploy` shows no version or image tag change. `git show HEAD:Cargo.lock | grep -A1 '^name = "fernjo' | grep -c 'version = "0.4.0"'` prints 9 (`git diff` shows nothing of the lock file). `git diff --name-only <CAND>..HEAD` lists only documents (`Docs/`, `*.md`) and test files (`tests/` folders, `tests.rs`, `*.test.ts`); anything else means repeating Task 8 on the platforms affected, or the owner defers the repeat.
- [ ] **Step 4: CI and dry run on that head:** push, `gh pr checks <pr> --watch` fully green (`rust`, `rust (windows)`, `workflows`, CodeQL included); the `release.yml` run of the same head is green, with "Check the binary for build paths" and the smoke tests in all four builds. If it did not start, `gh workflow run release.yml --ref feature/m17-security-gate-v0.5.0`.
- [ ] **Step 5: Write "v0.5.0 readiness":** the reusable checklist items, the command table, the known gaps (every open or deferred owner check, accepted findings, the held Dependabot pull requests, what is unverified: the released binary, real key and GitHub in an update, macOS tests, platforms not run), "For the release run" (bump `Cargo.toml`, `package.json`, `Cargo.lock`, `crates/fernjo-hub/deploy/compose.yaml` and `fernjo-hub.container`; `bash tools/check-release-version.sh v0.5.0`; the release pull request's own dry run; the post-release checks of the `0.5.0` entry in the roadmap), and one go or no-go line per area (security review, update path, installers, documentation) plus overall.
- [ ] **Step 6: Roadmap and merge.** Tick each task and criterion only with its evidence; status `done` with `completedOn` once the verdict is written and every owner check is run or deferred, otherwise `in-progress` and the verdict says what it waits for. Release `0.5.0` stays `open`. Generate, check, commit `docs(m17): v0.5.0 readiness and verdict`, push; `git diff --name-only <Step 2 head>..HEAD` lists only documents (say so). `gh pr ready <pr>`, wait for all checks, squash-merge to `dev`.
- [ ] **Step 7: Hand over:** the verdict, the open checks, and the release procedure as the next step, which starts only on the owner's instruction.
