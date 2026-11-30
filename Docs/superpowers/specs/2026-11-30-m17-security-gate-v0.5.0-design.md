# Milestone 17: security check and release readiness for v0.5.0 — design

Date: 2026-11-30 · Status: approved by the owner on 2026-11-30 · Roadmap: milestone 17 in `Docs/ROADMAP.md` · Branch: `feature/m17-security-gate-v0.5.0`

## Intent

v0.5.0 adds an mRemoteNG export, which can write passwords into a file, and an SFTP file panel, which takes names and data from a server and writes files on the user's device. It is also the first release that an installed v0.4.0 can offer as an update. So v0.5.0 is released only after an independent security check of what changed since v0.4.0 (124 files and about 30,500 added lines at the start of M17) and a written go or no-go verdict. M17 prepares the release and does not perform it.

## Goals

- Every area has a written, independent review, and every finding sits in `Docs/release-checklist.md` with severity, disposition and evidence.
- No High finding is open. Every Medium is fixed, or its remaining risk is recorded in `Docs/DECISIONS.md` with the owner's acceptance. Every Low is fixed or accepted by the owner with the reason recorded.
- The update path from v0.4.0 to the candidate is run on every platform at hand, as far as it can be run before the release, and the result recorded.
- A go or no-go verdict for v0.5.0 is written, naming every known gap and every owner check that is still open or deferred.

## Non-goals

- No release: no version bump in a commit, no release branch, no tag, no PR to `main`.
- No new features. UI changes only where a finding needs one.
- No cleanup of known minor problems beyond the rule in "Known items" (gate only).
- No change to the release workflow for the open v0.4.0 item "publish attaches only what was signed and verified" (review row 98): it stays in the backlog.
- No signing rehearsal: the signing path ran for real at v0.4.0 and the release workflow is unchanged since that tag.
- No code signing or notarisation.
- No dependency updates for their own sake: the Dependabot pull requests #76 to #79 (two CodeQL actions, `svelte-eslint-parser`, `keyring-core` 1.0.1 to 1.1.0) are held until after v0.5.0, so the reviewed code, the final-head evidence and the update run stay valid. None of them fixes an open alert. A security alert that appears during M17 reopens this for the dependency concerned. The verdict names the held updates. *(Builder's pick, left to the builder by the owner.)*

## Anti-goals

- A finding "fixed" without a test or recorded check that fails without the fix.
- A High or Medium fix that nobody but its author has read.
- Reviewers that saw each other's findings or were handed the expected conclusions.
- The run with rebuilt test versions reported as if the released v0.4.0 had updated.
- The real signing key or its password reaching this machine, a file in the repository, a log, a reply or a shell history.
- Anything shown as verified that was not run.
- Weakening a check, the workflow policy or the environment protection, skipping a test or adding a `deny.toml` ignore just to get green.

## Constraints

- Everything in `CLAUDE.md`, in particular: secrets stay in Rust; the three-places rule for commands; GitHub-hosted runners only; Dependabot pull requests are never merged by Claude; CodeQL alerts are dismissed only on the owner's word; releases are immutable and `v*` tags cannot move.
- The installed v0.4.0 asks only the real GitHub feed and trusts only the owner's key (`plugins.updater` in `src-tauri/tauri.conf.json`, no runtime override). It cannot be given a test feed.
- A build made with `tools/update-test.conf.json` accepts any update signed with a published key. No workflow may name that file (`update_test_config_is_never_used_by_a_release` in `src-tauri/tests/tauri_conf.rs`), and such a build is never published or handed to anyone else.
- Evidence says where each command ran. On the development machine native `cargo test`, `cargo deny` and WebView2 work again; the Linux image `fernjo-dev` is there for the tests that need the OpenSSH container. CI runs tests on Linux and Windows; macOS code is only compiled, by the release workflow's builds.
- A real-app check by the builder is evidence, not an owner check, unless the owner says so for that check.
- The repository is public. A finding that affects an already released version is raised to the owner before its description is pushed.
- Review reports are working files under `.superpowers/` (gitignored); the findings go into `Docs/release-checklist.md`.

## Approaches

The owner left all three picks below to the builder.

**The update test.** The roadmap asked to update an installed v0.4.0 through a test feed, which that build cannot do (Constraints).

- A. *Rebuild both versions with the test settings (chosen).* v0.4.0 from its tag and the candidate numbered 0.5.0, built on each platform's own machine. Runs v0.4.0's update code and install step and shows whether the data survives. Does not show the released binary, the real key or GitHub.
- B. *Make the installed v0.4.0 treat a local server as GitHub* (name redirect, own trusted root certificate, candidate signed with the real key). The real binary, but it changes system trust settings on real machines and creates a genuinely signed, unreleased 0.5.0. Feasibility was not checked.
- C. *No run before the release*, only the check already in the v0.5.0 release acceptance. No work, but a failure shows after publishing and needs a manual reinstall.

For A, building the test versions in CI was also considered and dropped: it needs the guard test above loosened, and workflow artifacts of a public repository can be downloaded by anyone signed in to GitHub.

**Width of the milestone.**

- *Gate only (chosen).* Known items go through triage like findings.
- *Gate plus cleanup* (review row 98, the SFTP screen problems). New code just before the release, and the publish change would only run fully during the release itself.

**Split of the reviews.**

- *By feature (chosen).* Each reviewer follows one risk from end to end.
- *By code layer.* Simpler to hand out, but a hostile file name that travels from server to screen to disk is split between reviewers.
- `/security-review` and scans alone are ruled out: the roadmap asks for an independent review per area.

## Design

### Order

Threat model, then reviews and scans, then triage and fixes, then the update run, then the gate. The owner checks that can find defects in new code (SFTP on macOS and Linux) are asked for at the start, with installers from a release workflow dry run of this branch, so their results can arrive before triage. *(Builder's call.)*

### 1. Threat model

A new `Docs/DECISIONS.md` entry "M17 threat model" that adds to the M11 and M14 ones what v0.5.0 brings: the export file with and without passwords, the master password, the vault entries read for an export, the import changes, SFTP names, listings and file contents, local files read and written, drag and drop, the delete, rename and upload commands the webview can call, and the new dependency `russh-sftp`. Per asset it states what touches secrets, the data folder, the network and the webview, and what a hostile or compromised server, imported file, other process on the device or on the server, and webview script can do. It names the accepted trust assumptions and is the reviewers' brief.

### 2. Independent reviews

Five fresh read-only subagents on the strongest available model, each with only its own brief: the threat model entry, its file list, the severity scale (as written under "Findings" in the "v0.3.0 security review" and "v0.4.0 security review" of `Docs/release-checklist.md`, with High covering both authentication and signature bypass; *builder's call*), and the known items (stated with their disposition, without the reasoning). Probes only in a scratch folder.

1. **SFTP against a hostile server:** the channel, client, path and listing code and remote delete in `crates/fernjo-ssh/src/sftp/`, the pinned `russh-sftp` source, memory and time bounds, and that a bad server cannot freeze the terminal or the app.
2. **SFTP local files:** download, upload, walk, jobs and local name rules: a server name on its way to disk, links, overwrite questions, part files, other local processes.
3. **App side:** the session manager, `sessions/files*`, `sftp_commands.rs`, `file_drop.rs` and the close, quit and restart paths they touch: no local path from the webview, lifetime of transfers, the no-secret guard.
4. **mRemoteNG export and import:** the `fernjo-import` changes and their commands: what a file with passwords leaks, master password handling, export target, escaping of hostile names, the importer changes of M15.
5. **Web view and AppImage entry:** the UI changes (names shown as text, dialogs, reload keys, what a script can reach), capability file and CSP, and `app_menu.rs` (what it writes below the home folder).

Every changed file that is not documentation belongs to at least one file list; the checklist names any that was left out, with the reason.

### 3. Scans and checks

- `/security-review` over the whole range `v0.4.0..HEAD`. Its default range is the diff against `origin/HEAD`, which is `main` and is the same commit as `v0.4.0` today; the evidence records that this still holds when it runs.
- `cargo deny check`, `pnpm audit --prod`, open Dependabot and CodeQL alerts (`gh api`), `bash tools/check-workflows.sh`, gitleaks over the history.
- Secrets stay in Rust: the no-secret guard covers every command added since v0.4.0; nothing secret reaches `connections.json`, `settings.json`, logs, sync data, update or transfer data or webview storage.

### 4. Known items

These enter the triage table before or beside the reviews and are rated like findings (section 5).

- **Fixed in any case:** the release script test `release_publish_waits_for_the_hub_image` (`tools/test-release-scripts.sh`) failed three times in CI on an unchanged workflow (twice on 2026-11-29, passing on a rerun, and once more on Dependabot pull request #78). CI job `workflows` runs it and is a required check, so it can block the milestone or release pull request; `release.yml` does not run it. The likely cause (a reader that exits early, so the writer gets SIGPIPE under `pipefail`) is read from the code and has to be reproduced first. Other assertions in the script pipe into an early-exiting reader the same way, so the fix covers the pattern.
- **"M16: accepted limits of the SFTP file panel"** in `Docs/DECISIONS.md`: put to the owner for acceptance.
- **M16 review leftovers, interface:** the `no_shell` sentence is wrong for an error that is not visible; two refusals are not full sentences; no transfer mark on the Files button in the vault view; a deep breadcrumb clips the current folder; the splitter in a narrow window overwrites the stored width; focus falls to the page after cancel or "Clear finished"; no keyboard route from the terminal to the file list; "0 B of 0 B" for empty files; the default right-click menu may offer "Reload" outside tree, list, terminal and remote desktop (unverified).
- **M16 review leftovers, engine:** a channel confirmed after the connect timeout is never closed; one unreadable entry fails a whole local folder on upload; name checks are quadratic on huge folders when a listing fails; a failing random source for temporary names panics.
- **M16 review leftovers, tests:** the fallback for volumes without hard links is untested; the Windows short-name test skips silently on volumes without short names.
- **M15, owner decision:** should the importer keep an empty, non-inherited user name or domain as a blank setting, so a local account does not take its folder's domain?
- **M15 review leftovers:** "Include passwords" stays ticked when the dialog is reopened; a chosen folder that vanished shows a blank choice (the export is refused on purpose); the guard against a second export while one runs is untested; the report list cannot be reached with Tab; an entry stripped of its domain keeps a `user@domain` name; the writer checks size per node (about six times memory overshoot); an unsupported colour depth is written as 32 without a report line; the fixture check mode accepts an empty expected list and does not compare node kind or depth; the round-trip tests carry their own copy of the `connect_plan.rs` rules.
- **Layout:** at the 900x600 minimum window with an empty tree the sidebar footer overflows by 7 px.
- **Stays in the backlog, listed as known:** review row 98. The accepted `glib` Dependabot alert is checked again by the scans.

Other backlog ideas are not part of a gate and stay where they are.

### 5. Triage and fixes

- A section "v0.5.0 security review" in `Docs/release-checklist.md`, in the style of the earlier ones: reviewer severity and ruling both kept where they differ, numbering continued after row 108.
- High and Medium are fixed, test first; each gets a second read by a fresh reviewer who sees the finding and the fix diff.
- No Low is fixed without asking, whether it is a known item or new from a review. The builder proposes fix or accept for each; the owner decides them in the batch, and the chosen fixes follow before the update run. The flaky release test is the one exception.
- A finding that only a real app on one platform can prove counts as fixed when its headless test or recorded check fails without the fix and passes with it. The proof on the real platform is then an owner check, run or deferred by the owner and named in the verdict.
- The work runs to the end of the reviews and the fixes that need no owner, then stops once with one batch: acceptances, the M15 decision, CodeQL dismissals, any stop-rule item. A High that cannot be fixed is raised at once.

### 6. The update run

A rehearsal of the first update, on the final candidate after the fixes, following "Update check against a local test feed" in `Docs/release-checklist.md` with these differences:

- The old build is the `v0.4.0` tag, unchanged. The new build is the candidate with the version set to 0.5.0 locally, never committed. Both are debug builds with `tools/update-test.conf.json`.
- Windows is built on the development machine, macOS on the owner's Mac and the AppImage on the owner's CachyOS laptop, with exact commands from the builder. The Mac and the laptop need Rust, Node and pnpm.
- The test builds use the real data folder: back it up first and compare the hashes of `connections.json`, the vault and `settings.json` afterwards. On Windows the test build replaces the installed fernjo; the steps end with the released v0.4.0 installed again and the test builds removed.
- Expected: the update window offers 0.5.0 with its notes, the app closes, the new version starts, the three files are unchanged, Windows asks for no administrator rights.
- A failure is a finding and rated. A later change to the updater, packaging, startup or a file format means running it again on the platforms affected.
- A platform that is not run is named as open in the verdict. *(Builder's call:)* it does not block a "go" by itself; the owner decides.

The released binary, the real key and GitHub remain with the v0.5.0 release acceptance (an installed v0.4.0 offers the release and updates), which stays unchanged.

### 7. Release-readiness gate

A "v0.5.0 readiness" section in `Docs/release-checklist.md` following the reusable checklist: gate commands with results on the final head and where each ran, CI of the milestone pull request green, a release workflow dry run on that head (installers, smoke tests, hub image, build path check), `CHANGELOG.md` `[Unreleased]` short and readable, `README.md`, `SECURITY.md` and the privacy statement true for the export and the file panel, known gaps, one go or no-go line per area and overall.

*(Builder's call, as in M14:)* the dry run is taken on the milestone head. The version bump, the hub image tags and `check-release-version.sh v0.5.0` belong to the release branch; the gate names the files to change. The release pull request's own dry run is recorded when the release is made.

### 8. Owner checks

Listed with commands or steps; the owner runs or consciously defers each:

- the update run (section 6);
- M16: the SFTP panel on macOS and Linux (block "Open manual checks (owner)" and the milestone's "Manual, owner" criterion);
- M15: the optional checks still in that block;
- the M13 checks and the older ones deferred at v0.4.0, by reference;
- the real-platform proofs of any fix (section 5).

M17 is done when the verdict is written and every check is either run or deferred by the owner.

### Roadmap and docs

A scope-change entry dated 2026-11-30: the end-to-end update task and the last acceptance criterion become the run with rebuilt test versions (section 6); the dry run is taken on the milestone head and the version change stays with the release branch; the flaky release test is added. `Docs/DECISIONS.md` gets the threat model and the owner's decisions, `CLAUDE.md` only lasting facts, `CHANGELOG.md` only if a fix changes what a user sees.

## Stop rules

Stop and ask the owner when: a High cannot be fixed within the milestone; a fix would change the pinned public key or endpoint, a file format or a wire contract; a fix needs the workflow policy or the environment protection loosened; a finding contradicts an owner decision; a dependency change passes `cargo deny check` only with a new ignore; the update run shows a defect in v0.4.0's own updater, which v0.5.0 cannot repair; a finding affects a released version.

## Left to the builder

Task breakdown and order within the sequence above, reviewer prompts and file lists in detail, test names, the exact commands of the update run (including how to keep sync from changing the compared files, and a fallback if the AppImage cannot be built on the laptop), severity rulings (with the reviewer's rating kept), and the wording of the verdict.
