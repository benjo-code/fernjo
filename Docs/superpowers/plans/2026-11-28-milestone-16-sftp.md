# M16 SFTP File Browser Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An open SSH tab shows the remote files next to the terminal; the user can upload (dialog or drop), download, rename, delete and create folders without a second login.

**Architecture:** A Tauri-free `sftp` module in `fernjo-ssh` runs `russh-sftp`'s `RawSftpSession` over fernjo's own in-memory pipe to a second channel of the tab's SSH connection, and holds all limits, name rules and transfer engines. `src-tauri` holds per session the shown listing and a one-at-a-time job queue; the webview addresses remote entries as (listing id, index) and never names a local path. The Svelte side is view state only.

**Tech Stack:** Rust 2024, russh 0.65.1, russh-sftp 4.0.0 (`raw-string`), Tauri 2, Svelte 5 + TypeScript, Vitest.

**Spec:** [Docs/superpowers/specs/2026-11-28-m16-sftp-design.md](../specs/2026-11-28-m16-sftp-design.md). Read it before your task; its tables and sentences are binding.

## Global Constraints

- Dependency: `russh-sftp = { version = "=4.0.0", features = ["raw-string"] }`. Only `RawSftpSession` is used, never `SftpSession`.
- `fernjo-ssh` never depends on Tauri. All logic is Rust; TypeScript presents.
- Limits (exact): SFTP packet 256 KiB · 10 000 entries per listing · name 1024 bytes, 4 MiB names per listing · remote path 4096 bytes · listing read 60 s, 100 empty replies in a row · job 100 000 items, 64 levels, 16 MiB name bytes · 1 running and 100 waiting jobs per session · request timeout 60 s · 16 requests × 32 KiB in flight · 100 report lines per job · download at most 64 MiB above the announced size · clean-up wait on quit 2 s · new name 1 to 255 bytes · pending drop 30 s.
- Temporary files end in `.<16 hex>.fernjo-part` and are created exclusively, locally and remotely.
- Remote bytes are untrusted everywhere: names, paths, link targets, error texts (never shown; fernjo uses its own sentences).
- No command takes a local path from the webview. Every new `#[tauri::command]` follows the three-places rule and the no-secret guard (CLAUDE.md).
- UI uses only tokens of `ui/src/styles/tokens.css`, follows `DESIGN.md`, text in English. New text inputs carry `autocomplete="off"`.
- TDD: write the test, see it fail, implement, see it pass, commit. Conventional Commits, no attribution lines. Stage files by name. Branch `feature/m16-sftp`; do not push unless told.
- Tick the matching roadmap task as soon as it is finished (`Docs/roadmap.json`, then `dotnet run tools/roadmap.cs -- generate`). At the start of Task 1 set M16 to `in-progress`.
- **Native cargo is blocked on this machine.** Run it in the Linux image. Define in each Bash call that needs it (`cg <cargo args>`):

```bash
cg() { MSYS_NO_PATHCONV=1 docker run --rm -v "d:/VS-Code/fernjo:/src" -v fernjo-target:/target -v fernjo-cargo:/opt/cargo/registry -v fernjo-rustup:/opt/rustup ${CG_ARGS:-} fernjo-dev bash -c "cd /src && export CARGO_TARGET_DIR=/target CARGO_HOME=/opt/cargo && cargo $*"; }
```

- Tests against the OpenSSH container (always stop it afterwards; `--offline` because the network is the server's):

```bash
eval "$(tools/ssh-test-server.sh start)"
export CG_ARGS="--network container:fernjo-ssh-test -e FERNJO_TEST_SSH_ADDR=127.0.0.1:2222 -e FERNJO_TEST_SSH_USER -e FERNJO_TEST_SSH_PASSWORD -e FERNJO_TEST_SSH_KEY_ED25519=unused -e FERNJO_TEST_SSH_KEY_RSA=unused -e FERNJO_TEST_SSH_KEY_ENCRYPTED=unused -e FERNJO_TEST_SSH_KEY_PASSPHRASE=unused -e FERNJO_TEST_SSH_KEY_UNAUTHORISED=unused"
cg test --offline -p fernjo-ssh --test sftp_server
tools/ssh-test-server.sh stop
```

- Windows-only and macOS-only code is compiled only by CI. Keep platform decisions in pure functions that take the platform as a parameter, so they are tested here.

## Review Focus

1. A server whose listing carries no file type: files must still be downloadable (the walk asks with `lstat`). Task 5.
2. Empty files and empty folders: they arrive as empty files and folders, in both directions. Tasks 6 and 7.
3. A local target folder that refuses writes: each item fails with a sentence, nothing partial is left. Task 6.
4. An upload source that vanished or cannot be read: that item fails, the rest uploads. Task 7.
5. Clicking through folders quickly: the panel ends on the last folder asked for, never an older reply. Tasks 8 and 11.

## File Structure

| File | Responsibility |
|---|---|
| `crates/fernjo-ssh/src/sftp/mod.rs` | public exports, `SftpOptions`, `JobLimits`, constants |
| `…/sftp/error.rs` | `SftpError`, codes, mapping from `russh-sftp` |
| `…/sftp/path.rs` | `RemotePath`, `display_name`, `check_new_name` |
| `…/sftp/client.rs` | `SftpClient`: requests, loss handling, listing, new folder, rename |
| `…/sftp/channel.rs` | pipe and two copy tasks between an SSH channel and `russh-sftp` |
| `…/sftp/local.rs` | local name rules, `NameClaims`, temp names |
| `…/sftp/job.rs`, `walk.rs` | hooks, cancel, report; bounded walks |
| `…/sftp/delete.rs`, `download.rs`, `upload.rs` | one engine each |
| `crates/fernjo-ssh/src/session.rs` | `SftpOpener`, opening from `pump`, ending signal |
| `crates/fernjo-ssh/tests/sftp_support/mod.rs` | in-process fake SFTP server (also used by the app tests) |
| `src-tauri/src/sessions/files.rs` | per-session listing, queue, job runner, lifetime |
| `src-tauri/src/sftp_commands.rs` (+ `sftp_commands/tests.rs`) | commands, wire types, dialogs |
| `src-tauri/src/file_drop.rs` | pending drop and position conversion |
| `ui/src/lib/files.svelte.ts` | `FilesStore` (view state) |
| `ui/src/lib/components/{FilePanel,FileList,TransferList,NameDialog}.svelte` | the panel |

---

### Task 1: The library passes the dependency check

**Files:** Modify `Cargo.toml`, `crates/fernjo-ssh/Cargo.toml`, `Cargo.lock`, `Docs/DECISIONS.md`, `Docs/roadmap.json`. Create `crates/fernjo-ssh/src/sftp/mod.rs`; modify `crates/fernjo-ssh/src/lib.rs` (`pub mod sftp;`).

**Produces:** workspace dependency `russh-sftp`; `fernjo-ssh` dependencies `russh-sftp`, `getrandom`, `unicode-normalization` (workspace) and tokio feature `fs`; dev-dependency tokio feature `test-util`.

- [ ] **Step 1: Pin the feature with a test** in `sftp/mod.rs`:

```rust
#[test]
fn remote_names_keep_their_bytes() {
    let name = russh_sftp::protocol::SftpString::from(b"a\xff".to_vec());
    assert_eq!(name.as_bytes(), b"a\xff");
}
```

- [ ] **Step 2:** Run `cg test -p fernjo-ssh remote_names_keep_their_bytes`. Expected: compile error (no `russh_sftp`).
- [ ] **Step 3:** Add the dependencies. Run the test again: PASS (it does not compile without `raw-string`).
- [ ] **Step 4:** Run the dependency check: `cg install cargo-deny --locked --root /target/tools`, then `MSYS_NO_PATHCONV=1 docker run --rm -v "d:/VS-Code/fernjo:/src" -v fernjo-target:/target -v fernjo-cargo:/opt/cargo/registry -v fernjo-rustup:/opt/rustup fernjo-dev bash -c "cd /src && CARGO_HOME=/opt/cargo /target/tools/bin/cargo-deny check"`. Expected: `advisories ok, bans ok, licenses ok, sources ok`. **If it fails, stop and report to the owner: the design goes back (spec, "Facts").** Do not add an ignore or a licence.
- [ ] **Step 5:** DECISIONS entry "M16: SFTP through `russh-sftp` 4.0.0": the three approaches of the spec, why `=4.0.0` with `raw-string`, why only `RawSftpSession`, why our own pipe, the `cargo deny` result.
- [ ] **Step 6:** Commit `feat(ssh): add russh-sftp for the file browser (M16)`.

---

### Task 2: SFTP client, remote paths and capped listings

**Files:** Create `sftp/{error,path,client}.rs`, `tests/sftp_support/mod.rs`, `tests/sftp_listing.rs`. Modify `sftp/mod.rs`.

**Produces** (all re-exported from `fernjo_ssh::sftp`):

```rust
pub struct SftpOptions { pub request_timeout: Duration, pub listing_timeout: Duration, pub delivery_timeout: Duration, pub limits: JobLimits } // Default: 60 s, 60 s, 5 s, JobLimits::default()
pub struct JobLimits { pub items: usize, pub depth: usize, pub name_bytes: usize } // Default: 100_000, 64, 16 MiB
pub enum SftpError { Unavailable, Lost, TimedOut, SessionEnded, NotFound, PermissionDenied, NameExists,
    InvalidName, InvalidPath, NotAFolder, Refused, ListingFailed, JobTooLarge, Cancelled }
impl SftpError { pub fn code(&self) -> &'static str; pub fn is_lost(&self) -> bool } // lost: Lost, TimedOut, SessionEnded
pub struct RemotePath; // always absolute, ≤ 4096 bytes, no NUL
impl RemotePath { pub fn new(bytes: Vec<u8>) -> Result<Self, SftpError>; pub fn join(&self, name: &[u8]) -> Result<Self, SftpError>;
    pub fn parent(&self) -> Option<Self>; pub fn as_bytes(&self) -> &[u8]; pub fn file_name(&self) -> Option<&[u8]>;
    pub fn display(&self) -> String; pub fn crumbs(&self) -> Vec<RemotePath> } // crumbs: "/", then each level down to self
pub fn display_name(bytes: &[u8]) -> String;
pub fn check_new_name(name: &str) -> Result<(), SftpError>;
pub enum EntryKind { Folder, File, Link, Other }
pub struct Stat { pub kind: EntryKind, pub size: Option<u64>, pub permissions: Option<u32>, pub mtime: Option<u32> }
pub struct Entry { pub name: Vec<u8>, pub kind: EntryKind, pub size: Option<u64>, pub mtime: Option<u32> }
pub struct Listing { pub path: RemotePath, pub entries: Vec<Entry>, pub truncated: bool, pub left_out: u64 }
#[derive(Clone)] pub struct SftpClient;
impl SftpClient {
    pub async fn start<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(stream: S, options: SftpOptions) -> Result<Self, SftpError>;
    pub async fn home(&self) -> Result<RemotePath, SftpError>;                       // realpath(".")
    pub async fn resolve_typed(&self, current: &RemotePath, text: &str) -> Result<RemotePath, SftpError>; // then realpath
    pub async fn list(&self, path: &RemotePath) -> Result<Listing, SftpError>;       // dropping the future closes the handle
    pub async fn stat(&self, path: &RemotePath) -> Result<Option<Stat>, SftpError>;  // None: not there
    pub async fn lstat(&self, path: &RemotePath) -> Result<Option<Stat>, SftpError>;
    pub fn is_lost(&self) -> bool;
    pub fn close(&self);
    pub async fn closed(&self); // resolves once the client's tasks and stream are gone
}
```

Kind comes from `permissions & 0o170000` (`0o040000` folder, `0o100000` file, `0o120000` link, else and when absent `Other`). Errors: status `NoSuchFile` → `NotFound`, `PermissionDenied` → `PermissionDenied`, `ConnectionLost`/`NoConnection` → `Lost`, other status → `Refused`; `Timeout` → `TimedOut`; `Limited` → `Refused`; anything else → `Lost`. Every lost error closes the client; later calls return `Lost`. `display_name`: lossy UTF-8 with control characters and U+061C, U+200E, U+200F, U+202A–U+202E, U+2066–U+2069 replaced by U+FFFD. A server path from `realpath` that is not a valid `RemotePath` → `InvalidPath`. Error sentences: `Unavailable` is "This server does not offer file access (SFTP)."; every other variant gets one sentence that says what happened and, where useful, what to do.

- [ ] **Step 1: Fake server.** `tests/sftp_support/mod.rs`: an in-memory file tree served through `russh_sftp::server::Handler` over `tokio::io::duplex`, behind a relay that can be cut. API: `Fake::new().dir(path).file(path, bytes).link(path, target).behaviour(b)`, `start(fake, options) -> (SftpClient, Control)`, `Control::{read(path) -> Option<Vec<u8>>, exists(path), mode(path), open_handles(), cut()}`. `Behaviour`: `Entries(Vec<(Vec<u8>, u32)>)` (raw names and modes), `EndlessListing`, `EmptyReplies`, `SlowListing(Duration)`, `Stall(Op)`, `OversizePacket`; later tasks add variants. Generate endless and large content on demand (Task 7 measures memory). Cases `russh-sftp`'s server cannot express are written as raw packets.
- [ ] **Step 2: Failing tests** in `tests/sftp_listing.rs`, with short timeouts (1 s) in `options`:

| Test | Assertion |
|---|---|
| `lists_kinds_sizes_and_times` | names, kinds (folder, file, link, other), size, mtime as served |
| `a_listing_stops_at_10_000_entries` | endless listing: 10 000 entries, `truncated` |
| `names_over_4_mib_truncate_the_listing` | 5 000 names of 1024 bytes: `truncated`, name bytes ≤ 4 MiB |
| `unusable_names_are_left_out_and_counted` | 1025 bytes, `a/b`, `a\0b`: `left_out == 3`; `.` and `..` ignored and not counted |
| `non_utf8_names_are_kept` | entry name `b"\xff\xfe"` |
| `a_hundred_empty_replies_end_the_read` | `listing_failed` |
| `a_slow_listing_hits_the_deadline` | `listing_failed` |
| `a_stalled_reply_loses_the_channel` | `sftp_timeout`, `is_lost()`, next call `sftp_lost`, `closed()` resolves |
| `an_oversize_packet_loses_the_channel` | `sftp_lost`, `closed()` resolves |
| `dropping_a_listing_closes_its_handle` | `open_handles()` returns to 0 |
| `an_unreadable_folder_is_permission_denied` | `remote_permission_denied`, client not lost |

Unit tests in `path.rs`: `display_name_marks_control_and_bidi_characters`, `new_names_follow_the_rules` (`""`, `.`, `..`, `a/b`, `a\0`, 256 bytes refused; 255 accepted), `paths_join_and_walk_up` (`/` has no parent; `/a/b` crumbs are `/`, `/a`, `/a/b`; 4097 bytes refused).

- [ ] **Step 3:** Run `cg test -p fernjo-ssh --test sftp_listing`. Expected: compile errors.
- [ ] **Step 4:** Implement. A reply that adds no entry counts as empty (also `.`-only replies). A drop guard sends `close` for the handle from a spawned task.
- [ ] **Step 5:** `cg test -p fernjo-ssh` and `cg clippy -p fernjo-ssh --all-targets -- -D warnings`: green.
- [ ] **Step 6:** Commit `feat(ssh): SFTP client with capped listings`.

---

### Task 3: Local name rules

**Files:** Create `sftp/local.rs`.

**Produces:**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Platform { Linux, Windows, MacOs }
impl Platform { pub fn current() -> Self }
pub struct LocalName { pub bytes: Vec<u8>, pub changed: bool }
pub enum NameRefusal { Invalid, TooLong }
pub fn local_name(remote: &[u8], platform: Platform) -> Result<LocalName, NameRefusal>;
/// Names one job has given out, per target folder.
pub struct NameClaims; // new(platform); claim(&mut self, folder: u32, name: Vec<u8>) -> Vec<u8>
pub fn temp_name(final_name: &[u8], max: usize) -> Vec<u8>; // "<name shortened to fit>.<16 hex>.fernjo-part"
```

Rules are the spec's table. Length limits: Linux 255 bytes, macOS 255 UTF-8 bytes, Windows 255 UTF-16 units. Reserved names compare the part before the first `.`, trailing spaces removed, ignoring case. A claim that collides (Linux: equal bytes; Windows: equal after lowercasing; macOS: equal after NFD and lowercasing) gets ` (2)`, ` (3)`, … before the last extension, the stem shortened when needed. Shortening never cuts inside a UTF-8 character.

- [ ] **Step 1: Failing tests** (all platforms, on every platform):

```rust
#[test] fn names_that_leave_the_folder_are_refused() { // for all three platforms
    for n in [&b""[..], b".", b"..", b"../x", b"/etc/passwd", b"a/b", b"a\0b"] { assert!(matches!(local_name(n, p), Err(NameRefusal::Invalid))); } }
#[test] fn windows_replaces_what_it_cannot_store() // "C:\\x" -> "C__x"; "a<>:\"|?*b" -> "a_______b"; "end. " -> "end__"; "..." -> "___"
#[test] fn windows_prefixes_device_names()          // "CON", "con.txt", "CON .txt", "LPT1.a.b", "COM¹", "conin$" get "_"; "CONSOLE", "COM10" unchanged
#[test] fn control_characters_become_underscores()  // b"a\x07\n" -> "a__" on all platforms
#[test] fn only_linux_keeps_non_utf8_bytes()        // b"a\xff": Linux unchanged; Windows and macOS "a\u{fffd}", changed
#[test] fn over_long_names_are_skipped()            // 256 'a' -> TooLong; 200 'é' -> TooLong on Linux, accepted on Windows
#[test] fn colliding_names_are_numbered()           // "A.txt","a.txt": Windows second is "a (2).txt", Linux unchanged; macOS NFC/NFD pair numbered; same name twice numbered everywhere; other folder not
#[test] fn temp_names_fit_and_do_not_repeat()       // 255-byte input stays ≤ 255, ends ".fernjo-part", two calls differ
```

- [ ] **Step 2:** `cg test -p fernjo-ssh local` fails; **Step 3:** implement; **Step 4:** passes.
- [ ] **Step 5:** Commit `feat(ssh): local names for downloaded files`.

---

### Task 4: A second channel on the tab's connection

**Files:** Create `sftp/channel.rs`, `tests/sftp_channel.rs`, `tests/sftp_server.rs`. Modify `session.rs`, `sftp/mod.rs`, `lib.rs`.

**Consumes:** `SftpClient::start`, `SftpOptions`.

**Produces:**

```rust
#[derive(Clone)] pub struct SftpOpener;              // re-exported as fernjo_ssh::SftpOpener
impl Session { pub fn sftp_opener(&self) -> SftpOpener }
impl SftpOpener {
    /// Opens a session channel with subsystem `sftp`, both steps bounded by the connect timeout.
    pub async fn open(&self, options: SftpOptions) -> Result<SftpClient, SftpError>;
    /// True from the moment the session started to end, before the connection is torn down.
    pub fn session_ending(&self) -> bool;
}
```

`pump` owns the russh handle: it takes open requests on an mpsc channel and polls the pending open **inside its `select!`**, one at a time, so the shell keeps draining. Before `connection.end()` it publishes "ending" on a `watch` channel that the opener and the pipe tasks read. `channel.rs`: `tokio::io::duplex(64 KiB)` towards `russh-sftp`; task *inbound* copies `ChannelMsg::Data` into the pipe, **each write bounded by `delivery_timeout`** (russh-sftp never leaves server data waiting, so a timeout means its reader is gone); task *outbound* copies the pipe into `data_bytes`. Either task ending, a lost client, `close()` or the session ending stops both at once (dropping both channel halves), then `close()` is sent on the channel, bounded by 2 s. Subsystem refused → `Unavailable`; session gone → `SessionEnded`.

- [ ] **Step 1: Failing tests** in `tests/sftp_channel.rs` against an in-process `russh::server` (copy the pattern of `tests/hostile_server.rs`: password login, PTY, echo shell; add the `sftp` subsystem):

| Test | Assertion |
|---|---|
| `a_refused_subsystem_is_unavailable` | `open` → `sftp_unavailable`; shell still echoes |
| `sftp_opens_while_shell_output_floods` | server streams output, the test drains it; `open` and `home()` succeed within 10 s |
| `a_bad_packet_during_a_blocked_write_does_not_stall_the_terminal` | the server grants the sftp channel a small window and stops consuming while the client has 16 writes in flight, then sends an oversize packet length followed by 1 MiB: the writes fail with a lost error, the shell echoes within 10 s, `client.closed()` resolves |
| `ending_the_session_frees_the_client` | after `session.close()`: `session_ending()`, `closed()` resolves, `open` → `sftp_session_ended` |

- [ ] **Step 2:** `cg test -p fernjo-ssh --test sftp_channel` fails to compile.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Passes. Then remove the delivery timeout temporarily and confirm the bad-packet test fails or hits its 10 s limit; restore it. Note the result in the commit message.
- [ ] **Step 5: Container tests** in `tests/sftp_server.rs` (use `support::server()`): `lists_the_home_folder` (`home()` is absolute, `list` succeeds); `a_cut_connection_loses_the_client` (connect through a TCP proxy inside the test, cut it: next call is a lost error within 10 s). Run them as in Global Constraints.
- [ ] **Step 6:** `cg test -p fernjo-ssh` green (existing session tests included). Commit `feat(ssh): open SFTP on the tab's connection`.

---

### Task 5: Job basics, walk, delete, new folder, rename

**Files:** Create `sftp/{job,walk,delete}.rs`, `tests/sftp_ops.rs`. Modify `client.rs`, `mod.rs`, `tests/sftp_support`, `tests/sftp_server.rs`.

**Produces:**

```rust
#[derive(Clone, Default)] pub struct Cancel; // cancel(), is_cancelled(), async cancelled()
#[derive(Clone, Default)] pub struct Progress { pub files_done: u64, pub files_total: u64, pub bytes_done: u64, pub bytes_total: u64, pub current: String }
pub struct OverwriteQuestion { pub name: String, pub link_target: bool }
pub enum Overwrite { Replace, Skip, ReplaceAll, SkipAll, Cancel }
pub trait JobHooks: Send + Sync {
    fn progress(&self, now: &Progress);                         // called often; the app throttles
    fn ask_overwrite(&self, question: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send;
    fn cancel(&self) -> &Cancel;
}
pub const MAX_REPORT_LINES: usize = 100;
#[derive(Default)] pub struct Report { pub lines: Vec<String>, pub more: u64 } // push(String)
pub enum Ending { Done, Cancelled, Failed(SftpError) }          // Done may carry report lines for failed items
pub struct Outcome { pub ending: Ending, pub report: Report }
impl SftpClient {
    pub async fn create_folder(&self, parent: &RemotePath, name: &str) -> Result<(), SftpError>;
    pub async fn rename(&self, from: &RemotePath, new_name: &str) -> Result<(), SftpError>; // same folder
}
pub async fn delete<H: JobHooks>(client: &SftpClient, targets: &[RemotePath], hooks: &H) -> Outcome;
```

`walk.rs` (crate-private): reads each folder completely, preorder, flat `Vec<Item { parent: Option<u32>, name: Box<[u8]>, kind, size: Option<u64>, incomplete: bool }>`, bounded by `JobLimits` over the whole job (selected entries are depth 1; all name bytes count). Above a limit → `JobTooLarge`. Left-out names (as in listings) get a report line and mark their folder `incomplete`. An `Other` item is looked up with `lstat` once. 100 replies in a row without an entry fail that folder. Every await in walk and engines also waits for cancel. Engine futures must be `Send`.

- [ ] **Step 1: Failing tests** in `tests/sftp_ops.rs` (a `Hooks` helper in `sftp_support` records progress and answers questions from a queue):

| Test | Assertion |
|---|---|
| `new_folder_and_rename_refuse_existing_names` | `name_exists`, nothing changed; `..` → `invalid_name`; success cases work |
| `delete_removes_inside_out_and_never_follows_a_link` | tree gone; a link's target (file and folder) still exists |
| `a_job_above_a_limit_changes_nothing` | each of items = 3, depth = 2, name_bytes = 10: `Failed(JobTooLarge)`, tree intact |
| `a_folder_with_an_unusable_name_is_kept_and_reported` | folder and the odd entry remain, siblings deleted, report line |
| `a_refused_item_is_reported_and_the_job_goes_on` | `Done`, one report line |
| `an_entry_without_a_type_is_looked_up` | listing without permissions: delete removes the folder with its content |
| `cancel_stops_a_delete` | `Cancelled`, later items remain |
| `a_cut_connection_fails_the_job` | `Failed` with a lost error |
| unit `a_report_keeps_100_lines_and_counts_the_rest` | 150 pushes: 100 lines, `more == 50` |

- [ ] **Step 2:** fails; **Step 3:** implement; **Step 4:** `cg test -p fernjo-ssh --test sftp_ops` passes.
- [ ] **Step 5:** Container test `new_folder_rename_and_delete_work`; run as in Global Constraints.
- [ ] **Step 6:** Commit `feat(ssh): SFTP delete, rename and new folder`.

---

### Task 6: Download

**Files:** Create `sftp/download.rs`, `tests/sftp_download.rs`. Modify `mod.rs`, `tests/sftp_support`.

**Consumes:** walk, `JobHooks`, `local_name`, `NameClaims`, `temp_name`.

**Produces:** `pub async fn download<H: JobHooks>(client: &SftpClient, sources: &[RemotePath], target: &Path, hooks: &H) -> Outcome;`

Existing folders merge without a question; a file where a folder must go, or the reverse, fails that item. Decisions beyond the spec's "Download" section: 16 reads of 32 KiB in flight, written in order; a short data reply is completed before the next offset is written. Local I/O through `tokio::fs`. Each folder on the way is checked with `symlink_metadata`: it must be a real folder (a link or junction fails the item). Right before the rename the target is checked again; a file that appeared meanwhile asks. Files the job wrote are remembered by identity (Unix `(dev, ino)`, Windows the canonical path); a name that resolves to one of them gets the next ` (n)` instead of replacing it. A sentence per failure; "the file changed or the server stopped early" for a short file.

- [ ] **Step 1: Failing tests** (`sftp_support` gains `TooMuchData`, `EmptyData`, `AnnounceSize(path, u64)`, `ShortReads(usize)`):

| Test | Assertion |
|---|---|
| `downloads_a_tree_byte_for_byte` | nested tree, a 1 MiB file, an empty file, an empty folder; progress ends at totals |
| `short_replies_are_completed` | `ShortReads(1000)`: bytes equal |
| `hostile_names_stay_inside_the_target` | names `../x`, `/etc/x`, `C:\x`, `CON`, `a\x07`, 300 bytes: nothing outside the target exists, report names the refused ones |
| `links_and_special_files_are_skipped_and_reported` | selected and nested link and socket: not created, report lines |
| `an_existing_local_link_is_never_written_through` (`#[cfg(unix)]`) | folder link and file link in the target: outside unchanged, items failed |
| `existing_files_ask_first` | Skip keeps old bytes; Replace replaces; ReplaceAll asks once; Cancel ends `Cancelled` |
| `folders_merge_and_wrong_kinds_fail_the_item` | no question for a folder; file/folder clashes fail those items only |
| `a_job_never_replaces_its_own_file` | server lists `a` twice, answer ReplaceAll: `a` and `a (2)` with their own bytes |
| `bad_data_fails_the_file_and_leaves_nothing` | `TooMuchData` (announced 0, 65 MiB served), `EmptyData`, short file, unannounced size above 64 MiB: no file, no `.fernjo-part` |
| `cancel_and_a_cut_leave_no_temporary_file` | cancel mid-file and `cut()` mid-file: target holds no partial file; outcomes `Cancelled` / lost |
| `an_unwritable_target_fails_each_item` | target is a regular file (permission bits do not stop root, which the test image runs as): one report line per item, nothing created, the file unchanged |

- [ ] **Step 2:** fails; **Step 3:** implement; **Step 4:** `cg test -p fernjo-ssh --test sftp_download` passes, `cg clippy -p fernjo-ssh --all-targets -- -D warnings` green.
- [ ] **Step 5:** Commit `feat(ssh): SFTP download`.

---

### Task 7: Upload, round trips and the memory bound

**Files:** Create `sftp/upload.rs`, `tests/sftp_upload.rs`, `tests/sftp_memory.rs`. Modify `mod.rs`, `tests/sftp_support`, `tests/sftp_server.rs`.

**Produces:** `pub async fn upload<H: JobHooks>(client: &SftpClient, sources: &[PathBuf], target: &RemotePath, hooks: &H) -> Outcome;`

Decisions beyond the spec's "Upload" section: a directly chosen source is canonicalised, then every file is opened with `fernjo_fs::open_regular`; local names that are not valid on the wire (Windows: unpaired surrogates) are reported. 16 writes of 32 KiB via `write_nowait`. When replacing: the temporary file is opened with the old `permissions & 0o7777`, and `fsetstat` sets them exactly before `close`; a refused `fsetstat` fails the item. A new target is renamed with plain `rename` after another `lstat` (asks if something appeared). A link to a file: target = `realpath` of the link, which must `lstat` as a regular file, else the item fails. Without `posix-rename@openssh.com`: remove, then rename; if that rename fails, **keep** the temporary file and name it in the report.

- [ ] **Step 1: Failing tests** (`sftp_support` gains `DenyCreate(dir)`, `NoPosixRename`, `FailRename`, `RealpathKeepsLinks`):

| Test | Assertion |
|---|---|
| `uploads_a_tree_via_temporary_names` | bytes equal incl. empty file and folder; fake saw only `.fernjo-part` writes; none left |
| `a_chosen_link_is_followed_and_inner_links_are_skipped` (unix) | |
| `existing_files_ask_and_keep_their_permissions` | mode `0o600` stays after Replace; Skip keeps bytes; folders merge without a question |
| `a_link_to_a_file_replaces_its_target` | question has `link_target`; link still a link; target new |
| `a_realpath_that_keeps_links_fails_the_item` | nothing replaced |
| `links_and_wrong_kinds_in_the_way_fail_the_item` | link where a folder goes, link to folder where a file goes, dangling link, file/folder clash |
| `a_folder_that_refuses_new_files_leaves_the_original` | report says why; original unchanged |
| `without_posix_rename_remove_then_rename` | replaced; with `FailRename` the temporary file stays and is named |
| `cancel_removes_the_temporary_file` | |
| `a_cut_connection_names_the_file_left_behind` | report names it; outcome lost |
| `a_long_name_uploads_through_a_shortened_temporary_name` | 255-byte name |
| `a_vanished_source_fails_only_that_item` | other files arrive, one report line |
| `a_job_above_a_limit_uploads_nothing` | small limits, local walk: `Failed(JobTooLarge)` |

- [ ] **Step 2:** fails; **Step 3:** implement; **Step 4:** passes.
- [ ] **Step 5: Container tests** in `sftp_server.rs`: `a_file_and_a_folder_round_trip_byte_for_byte` (upload a tree with an 8 MiB random file and a name with spaces, `'`, `#` and `é`; download into a second folder; compare all bytes), `replacing_keeps_the_mode` (`chmod 600` through the shell), `cancel_leaves_nothing_behind` (upload and download), `a_dropped_connection_ends_the_transfer` (TCP proxy cut mid-transfer, lost error within 10 s, no local temp), `the_terminal_answers_during_a_transfer` (echo returns while a 64 MiB upload runs). Run as in Global Constraints; all pass.
- [ ] **Step 6: Memory** in `tests/sftp_memory.rs` (copy the counting allocator of `crates/fernjo-import/tests/memory.rs`, one test at a time): `a_listing_far_above_the_cap_stays_bounded` (endless listing, peak < 32 MiB), `a_large_download_and_upload_stay_bounded` (256 MiB generated on demand each way, upload from a sparse file; peak < 32 MiB). Record both measured peaks in the commit message.
- [ ] **Step 7:** `cg test -p fernjo-ssh` green. Commit `feat(ssh): SFTP upload`.

---

### Task 8: App: the panel's channel and listings

**Files:** Create `src-tauri/src/sessions/files.rs`, `src-tauri/src/sftp_commands.rs`, `src-tauri/src/sftp_commands/tests.rs`. Modify `sessions.rs`, `lib.rs`, `vault_commands.rs` (guards), `src-tauri/Cargo.toml` (dev-dependency `russh-sftp`).

**Consumes:** `SftpOpener`, `SftpClient`, `Listing`, `RemotePath`, `check_new_name`.

**Produces:**

```rust
// sessions/files.rs: `Shared` gains `files: Arc<Files>`, created with the entry (it holds the session's `Arc<Sink>`), kept across reconnects
impl Files { fn connected(&self, opener: SftpOpener); /* #[cfg(test)], marks the session as having a shell */ fn attach_client(&self, client: SftpClient) }
impl SessionManager { pub(crate) fn files(&self, id: &str) -> Result<Arc<Files>, CommandError> } // not_found; session_not_connected without a shell (also RDP)
// sftp_commands.rs
pub async fn sftp_open(state: &AppState, id: &str) -> Result<ListingView, CommandError>;
pub async fn sftp_navigate(state: &AppState, id: &str, to: NavTarget) -> Result<ListingView, CommandError>;
pub async fn sftp_new_folder(state: &AppState, id: &str, listing: u64, name: String) -> Result<ListingView, CommandError>;
pub async fn sftp_rename(state: &AppState, id: &str, listing: u64, index: usize, name: String) -> Result<ListingView, CommandError>;
```

Wire (serde camelCase): `ListingView { listing: u64, path: String, crumbs: Vec<String>, entries: Vec<EntryView>, truncated: bool, leftOut: u64 }`, `EntryView { name: String, kind: "folder"|"file"|"link"|"other", size: Option<u64>, modified: Option<u32> }`, `NavTarget` tagged `to`: `{to:"entry",listing,index}`, `{to:"up"}`, `{to:"crumb",listing,index}`, `{to:"refresh"}`, `{to:"path",text}`. `SftpError` converts to `CommandError` with its code and sentence; new codes here: `listing_stale`.

Behaviour: `sftp_open` opens the channel if none is alive (one open at a time) and lists the remembered folder, falling back to home. Every listing gets a new id; the remembered folder follows it. A new navigation cancels a running read (the older call returns `cancelled`). `entry` on a link `stat`s it: a folder opens, anything else is `remote_not_a_folder` with "This link does not point to a folder. Links are not downloaded.". A failed navigation keeps the previous listing. `run()` calls `connected(session.sftp_opener())` before the session moves into `write_ops`. Document the commands in the module's top comment.

- [ ] **Step 1: Failing tests** in `sftp_commands/tests.rs` (include the fake with `#[path = "../../../crates/fernjo-ssh/tests/sftp_support/mod.rs"]`; make a session with `restore`, then `attach_client`):

| Test | Assertion |
|---|---|
| `open_shows_the_home_folder_and_remembers_the_folder` | |
| `entries_are_addressed_by_listing_and_index` | old id → `listing_stale`; bad index → `listing_stale` |
| `up_crumb_refresh_and_typed_paths_move` | relative typed path starts at the shown folder; 4097 bytes → `invalid_path` |
| `a_newer_navigation_wins` | slow listing, then a second one: first returns `cancelled`, the held listing is the second |
| `a_refused_folder_keeps_the_shown_listing` | |
| `new_folder_and_rename_return_the_fresh_listing` | `name_exists` otherwise |
| `without_a_shell_the_commands_say_so` | `session_not_connected`; unknown id `not_found` |

- [ ] **Step 2:** `cg test -p fernjo-app sftp` fails.
- [ ] **Step 3:** Implement, with the `handlers` wrappers, `generate_handler!`, `table()` entries (async plain functions through `tauri::async_runtime::block_on`) and `include_str!("sftp_commands.rs")` in the count guard.
- [ ] **Step 4:** `cg test -p fernjo-app` green (both guards).
- [ ] **Step 5:** Commit `feat(app): browse remote files of an SSH session`.

---

### Task 9: App: the job queue, transfers and session lifetime

**Files:** Modify `sessions/files.rs`, `sftp_commands.rs`, `sftp_commands/tests.rs`, `sessions.rs`, `sessions/tests.rs`, `lib.rs`, `updater.rs`, `state.rs`, `import_commands.rs` (`dialog_override` becomes `pub(crate)`), `vault_commands.rs`.

**Produces:**

```rust
pub fn sftp_delete(state, id, listing: u64, indices: Vec<usize>) -> Result<u64, CommandError>;            // job id
pub fn sftp_download_to(state, id, sources: Vec<RemotePath>, target: PathBuf) -> Result<u64, CommandError>; // NOT_A_COMMAND
pub fn sftp_upload_paths(state, id, folder: RemotePath, sources: Vec<PathBuf>) -> Result<u64, CommandError>; // NOT_A_COMMAND
pub fn sftp_cancel(state, id, job: u64) -> Result<(), CommandError>;
pub fn sftp_answer(state, id, job: u64, question: u64, answer: OverwriteAnswer) -> Result<(), CommandError>;
pub fn sftp_clear_finished(state, id) -> Result<Vec<u64>, CommandError>;
// handlers only (APP_HANDLE_EXEMPT):
//   sftp_download(app, id, listing, indices) -> Option<u64>
//   sftp_upload(app, id, listing, kind: UploadKind /* "files" | "folder" */) -> Option<u64>
impl SessionManager { pub(crate) fn close_all_and_wait(&self) } // close_all, then block ≤ CLEANUP_WAIT (2 s)
impl Files { fn has_unfinished(&self) -> bool; fn session_ended(&self) -> bool } // true: the end is not clean
```

`UiEvent::Job { job: JobView }` → `{kind:"job", job}`. `JobView { id, op: "download"|"upload"|"delete", label, state: "waiting"|"running"|"done"|"failed"|"cancelled", filesDone, filesTotal, bytesDone, bytesTotal, current, error: Option<String>, report: Vec<String>, moreLines, question: Option<{id, name, linkTarget}> }`. `OverwriteAnswer`: `"replace"|"skip"|"replaceAll"|"skipAll"|"cancel"`. New codes: `too_many_jobs`, `not_found` (unknown job or question).

Behaviour (spec "Transfers" and "Session lifetime"):
- One runner per session; events on every state change and progress at most every 250 ms per job; `report` only once finished; at most 100 finished jobs are kept.
- A job that fails with a lost error fails every waiting job and drops the client. If `opener.session_ending()` then, set `cut_off`.
- The dialog commands resolve listing → remote paths (or folder) and check the session **before** opening the dialog. Download starts at `AppState.last_download_dir` and updates it. Debug builds use `dialog_override()`.
- When the shell channel ends, `run()` asks `files.session_ended()`: it returns true when a job is unfinished or `cut_off`, then `ended.clean` becomes false; all jobs end, the client and opener are dropped, finished jobs stay.
- `shut_down` with unfinished jobs: mute the sink, remove the entry, cancel the jobs and do the rest of the shutdown after they ended or after 2 s. Without jobs it stays as today.
- `close_all_and_wait` replaces `close_all` in `ask_to_close` (lib.rs) and the update install path. Page load keeps `close_all`.
- Update the wire contract comment of `sessions.rs` (`job` event).

- [ ] **Step 1: Failing tests** (fake server unless marked):

| Test | Assertion |
|---|---|
| `a_download_reports_its_progress_and_result` | events: waiting, running, done; file exists |
| `one_job_runs_at_a_time_and_101_waiting_is_refused` | `too_many_jobs` |
| `an_overwrite_question_waits_for_the_answer` | question in the event; wrong ids `not_found`; Skip keeps the file |
| `cancel_ends_a_job_even_while_it_asks` | |
| `a_lost_channel_ends_every_job` | all `failed` with the error sentence; next command opens a new channel (attach again) |
| `clear_finished_removes_only_finished_jobs` | |
| `delete_runs_as_a_job` | |
| `a_session_with_unfinished_jobs_does_not_end_cleanly` | `session_ended()` true; false when all done |
| `closing_a_tab_removes_the_temporary_file` | after `close`, no `.fernjo-part` within 2 s |
| `close_all_and_wait_is_bounded` | server stalls the clean-up: returns after ≤ 3 s |
| `no_sftp_command_takes_a_local_path` | scan `include_str!("../sftp_commands.rs")`: no `#[tauri::command]` signature contains `Path` (as in `PathBuf`, `FilePath`), and its `String` parameters are only `id`, `name`; `NavTarget` has `String` only in `path` |
| container, in `sessions/tests.rs`: `a_shell_that_exits_during_an_upload_keeps_the_tab` | upload 64 MiB, type `exit`: disconnected event has `endedCleanly: false`, the job is `failed` |

- [ ] **Step 2:** fails; **Step 3:** implement (guards: `table()` for the plain functions, two `APP_HANDLE_EXEMPT` entries with reasons, `NOT_A_COMMAND` gains `sftp_download_to` and `sftp_upload_paths`).
- [ ] **Step 4:** `cg test -p fernjo-app` green; run the container test with `cg test --offline -p fernjo-app a_shell_that_exits` as in Global Constraints.
- [ ] **Step 5:** Commit `feat(app): transfer queue for the file panel`.

---

### Task 10: App: dropped files

**Files:** Create `src-tauri/src/file_drop.rs`. Modify `state.rs` (`file_drop: DropSlot`), `lib.rs`, `sftp_commands.rs`, `vault_commands.rs`.

**Produces:**

```rust
pub const DROP_LIFETIME: Duration = Duration::from_secs(30);
#[derive(Default)] pub struct DropSlot;
impl DropSlot { pub fn put(&self, paths: Vec<PathBuf>, now: Instant) -> u64; pub fn take(&self, id: u64, now: Instant) -> Option<Vec<PathBuf>>; pub fn clear(&self) }
pub fn css_position(x: f64, y: f64, scale: f64, windows: bool) -> (f64, f64); // windows: divided by scale; else unchanged
pub struct DropNotice { id: u64, count: usize, x: f64, y: f64 }               // event "files-drop", to "main"
pub fn sftp_upload_dropped(state, id, listing: u64, drop_id: u64) -> Result<u64, CommandError>; // code drop_expired
```

`on_window_event` handles `WindowEvent::DragDrop(DragDropEvent::Drop { paths, position })` on `main` (empty paths ignored); `on_page_load` clears the slot. The command checks session and listing first, then takes the drop. `drop_expired`: "That drop is no longer available. Drop the files again."

- [ ] **Step 1: Failing tests:** `a_drop_is_taken_once`, `a_drop_expires_after_30_seconds` (29 s taken, 31 s `None`), `a_newer_drop_replaces_the_older`, `only_windows_positions_are_scaled` (`(300, 150, 1.5)` → `(200, 100)` on Windows, unchanged elsewhere), `a_refused_upload_keeps_the_drop` (stale listing, then success), `the_notice_carries_no_path` (serialised `DropNotice` has exactly `id,count,x,y`).
- [ ] **Step 2:** fails; **Step 3:** implement, with the three places; **Step 4:** `cg test -p fernjo-app` and `cg clippy --workspace --all-targets -- -D warnings` green.
- [ ] **Step 5:** Commit `feat(app): drop files onto the file panel`.

---

### Task 11: UI: api and `FilesStore`

**Files:** Create `ui/src/lib/files.svelte.ts`, `ui/src/lib/files.test.ts`. Modify `types.ts`, `api.ts`, `testing.ts`, `sessions.svelte.ts`, `sessions.test.ts`.

**Produces:**

```ts
// types.ts: RemoteEntry, RemoteListing, NavTarget, TransferJob, OverwriteAnswer, DropNotice (shapes of Tasks 8-10); SessionEvent gains { kind: "job"; job: TransferJob }
// Api: sftpOpen(id), sftpNavigate(id,to), sftpNewFolder(id,listing,name), sftpRename(id,listing,index,name), sftpDelete(id,listing,indices),
//   sftpDownload(id,listing,indices), sftpUpload(id,listing,kind), sftpUploadDropped(id,listing,dropId), sftpCancel(id,job),
//   sftpAnswer(id,job,question,answer), sftpClearFinished(id), onFilesDrop(handler)
export interface SessionListener { job(tabId: string, job: TransferJob): void; state(tabId: string, state: SessionState): void; closed(tabId: string): void }
// SessionStore: 5th constructor parameter `listener?: SessionListener`
export interface TabFiles { open: boolean; listing: RemoteListing | null; busy: boolean; error: string | null; selected: SvelteSet<number>; sort: { key: "name" | "size" | "modified"; down: boolean }; jobs: TransferJob[] }
export class FilesStore implements SessionListener {
  constructor(api: Api, sessionIdOf: (tabId: string) => string | null)
  of(tabId): TabFiles; toggle(tabId); go(tabId, to: NavTarget); activate(tabId, index) // folder or link: go; file: download
  rows(tabId): { index: number; entry: RemoteEntry }[]; sortBy(tabId, key)
  select(tabId, index, mods: { toggle: boolean; range: boolean }); selectAll(tabId); step(tabId, delta: 1 | -1, range: boolean)
  newFolder(tabId, name); rename(tabId, index, name); remove(tabId); download(tabId, indices?); upload(tabId, kind); uploadDropped(tabId, dropId)
  cancel(tabId, job); answer(tabId, job, question, answer); clearFinished(tabId); unfinished(tabId): boolean
}
```

Rules: folders sort before the rest in both directions; names compare with `localeCompare`. A reply older than the latest request of that tab is dropped. `cancelled` errors are ignored; `listing_stale` refreshes; others show their message in `error`. A job that finishes refreshes an open panel. State `connected` with the panel open calls `sftpOpen`; leaving `connected` clears `busy` and the listing's selection but keeps jobs. `closed` forgets the tab.

- [ ] **Step 1: Failing tests** in `files.test.ts`: `opening the panel lists once`, `folders sort first in both directions`, `click, ctrl and shift select like the tree`, `activating a file downloads it, a folder opens it`, `a late older reply is ignored`, `a stale listing refreshes`, `a finished job refreshes the open panel`, `a reconnect reloads the open panel`, `unfinished is true for waiting and running jobs`; in `sessions.test.ts`: `job events reach the listener`.
- [ ] **Step 2:** `pnpm test files sessions` fails; **Step 3:** implement; **Step 4:** passes; `pnpm lint` green.
- [ ] **Step 5:** Commit `feat(ui): state for the file panel`.

---

### Task 12: UI: the panel, its button and shortcut

**Files:** Create `components/FilePanel.svelte`, `FileList.svelte`, `NameDialog.svelte` with `FilePanel.test.ts`. Modify `App.svelte`, `SessionArea.svelte`, `TabStrip.svelte`, `Icon.svelte`, `layout.svelte.ts`, `shortcuts.ts` and their tests.

**Produces:** `AppAction` gains `"toggleFiles"` (chord `e`; `SHORTCUTS` entry "Show or hide files", key `E`). `layout.svelte.ts`: `FILES_DEFAULT = 420`, `FILES_MIN = 300`, `TERMINAL_MIN = 320`, `clampFilesWidth(px, areaWidth)`, `LayoutStore.filesWidth` with `setFilesWidth`/`resetFilesWidth`, stored in `fernjo.layout.v1`. `TabStrip` props `filesEnabled`, `filesOpen`, `onfiles`. `FilePanel` props `{ tabId, files }`, root carries `data-files-panel={tabId}`.

Contents (spec "UI" and the sketch): header with Up, Refresh, breadcrumb (click the path to type one; Enter goes, Escape leaves), an "Upload…" button opening a menu with "Upload files…" and "Upload folder…", Download, New folder; list with Name, Size, Modified (sortable headers); the hint "Drop files here to upload"; notices for `truncated` ("Only the first 10 000 entries are shown.") and `leftOut`; "Not connected." instead of the list while disconnected. Keys: arrows (Shift extends), Enter, Backspace up, F2, Delete, F5, Ctrl/Cmd+A; context menu with Open, Download, Rename, Delete, New folder, Refresh. Delete confirms with `ConfirmDialog` (title `Delete “name”?` or `Delete N items?`, detail "Folders are deleted with everything inside. This cannot be undone."). `NameDialog` (modal, `aria-modal`, input `autocomplete="off"`) serves New folder and Rename. The panel sits right of the terminal behind a vertical `Splitter` (`invert`).

- [ ] **Step 1: Failing tests:** `shortcuts.test.ts`: `Ctrl+Shift+E and Cmd+E toggle files`, remote focus returns `null`, plain Ctrl+E stays with the shell. `TabStrip.test.ts`: `Files is enabled only for a connected SSH tab and shows whether the panel is open`. `layout.test.ts`: `the files panel never leaves the terminal under 320 px`. `FilePanel.test.ts`: `shows the path and entries`, `double click opens a folder and downloads a file`, `keys navigate, rename and delete after confirmation`, `delete asks and names what goes`, `new folder sends the typed name`, `says when only part of a folder is shown`, `says not connected`.
- [ ] **Step 2:** fails; **Step 3:** implement, following `DESIGN.md` (one yellow action per view); **Step 4:** `pnpm test` and `pnpm lint` green (includes `tokens.test.ts` and `secret-inputs.test.ts`).
- [ ] **Step 5:** Commit `feat(ui): file panel next to the terminal`.

---

### Task 13: UI: transfers, overwrite question, drop and close

**Files:** Create `components/TransferList.svelte`, `TransferList.test.ts`. Modify `FilePanel.svelte`, `App.svelte`, `TabStrip.svelte`, `files.svelte.ts`, `App.sessions.test.ts`, `TabStrip.test.ts`.

**Produces:** `export function dropTarget(at: Element | null): string | null` in `files.svelte.ts` (the `data-files-panel` of the closest ancestor).

Behaviour: each job shows its label, a progress bar with `bytesDone/bytesTotal` (delete: items), the current name, a cancel button while unfinished, its error or "Done, N problems" with an expandable report (plain text, "and N more"), and "Clear finished". A question shows `“name” already exists.` (link: `“name” is a link. The file it points to will be replaced.`) with Replace, Skip, Replace all, Skip all, Cancel; initial focus on Skip; the question is announced (`role="alert"`). `App` subscribes `onFilesDrop`, resolves `dropTarget(document.elementFromPoint(x, y))` and calls `uploadDropped` only when that is the active tab with an open panel and no modal. The tab close dialog's detail is "The session ends. Transfers that are not finished are stopped." when `files.unfinished(tab)`.

- [ ] **Step 1: Failing tests:** `TransferList.test.ts`: `shows progress and cancels`, `asks about overwriting and sends the answer`, `warns when a link target is replaced`, `lists the report and clears finished jobs`. `App.sessions.test.ts`: `a drop on the visible panel uploads`, `a drop elsewhere does nothing`, `the files shortcut opens the panel of the active SSH tab`. `TabStrip.test.ts`: `closing a tab with transfers says they stop`.
- [ ] **Step 2:** fails; **Step 3:** implement; **Step 4:** `pnpm test`, `pnpm lint`, `pnpm ui:build` green.
- [ ] **Step 5:** Commit `feat(ui): transfers, overwrite question and drop`.

---

### Task 14: Documentation, full check and evidence

**Files:** Modify `README.md`, `CHANGELOG.md`, `CLAUDE.md`, `Docs/DECISIONS.md`, `Docs/roadmap.json`, `Docs/ROADMAP.md`.

- [ ] **Step 1:** `CHANGELOG.md` `[Unreleased]`, short and for users: file panel for SSH tabs (browse, upload by button or drag and drop, download, rename, delete, new folder); needs SFTP on the server; nothing is overwritten without asking.
- [ ] **Step 2:** `README.md` feature list; `CLAUDE.md` a "SFTP (M16)" bullet (module map, the pipe and why, limits, no local path from the webview, `.fernjo-part`, the fake server, lifetime rules); `DECISIONS.md` the calls made while building, the recorded limits (non-atomic replace without `posix-rename`, owner and group may change, temporary files after crash or Dock quit, drop limits).
- [ ] **Step 3:** Full check, all green, outputs kept for the evidence: `cg fmt --all --check`, `cg clippy --workspace --all-targets -- -D warnings`, with the container server running (Global Constraints) `cg test --offline --workspace -- --skip a_killed_connection_is_connection_lost` (that test needs `docker` inside the image; say it was skipped, CI runs it), `cargo-deny check` (Task 1 command), `pnpm test`, `pnpm lint`, `bash tools/test-release-scripts.sh`.
- [ ] **Step 4:** Real-app check on Windows if a build is at hand (CLAUDE.md DevTools recipe, scratch `FERNJO_DATA_DIR`, container server, never the user's mouse or keyboard; `FERNJO_DIALOG_FILE` works in debug builds only): open the panel, browse, download, upload, drop is owner-only. If no build can run here, say so and leave it open.
- [ ] **Step 5:** Roadmap: tick tasks; tick acceptance criteria only with their proof (test names and command results); the CI-dependent one waits for the pull request's checks; the owner's manual check stays open and is added to the block "Open manual checks (owner)" with steps for Windows, macOS and Linux (including a drag into the panel). `dotnet run tools/roadmap.cs -- generate` and `-- check`.
- [ ] **Step 6:** Commit `docs(m16): record the SFTP file browser`. Then superpowers:finishing-a-development-branch (PR to `dev`; set `done` with date only when CI is green and the criteria allow it).
