# M16: SFTP file browser (design)

Date: 2026-11-28. Milestone 16 in [`Docs/roadmap.json`](../../roadmap.json).

Marks: **(owner)** = chosen by the owner in the design talk, or proposed there and accepted. **(call)** = decided while writing this document, or added while building it; the owner may overrule it. Everything not marked comes from the roadmap entry or from how fernjo already works.

## Intent

Today the owner copies files with `scp` on the command line. mRemoteNG's file transfer never made sense to them. fernjo gets a file panel next to an open SSH terminal that is **easy and works** **(owner)**: open it, drop files in to upload, select files and download them. No second login, no host or password typed again, no protocol to choose.

## Goals

- A **Files** button on an SSH tab opens a panel next to the terminal that uses the login the tab already has **(owner)**.
- Browse the server; upload files and folders (dialog or drop from the file manager); download files and folders; rename; delete; create folders.
- Progress and cancel for everything that takes time.
- Nothing is overwritten without asking, nothing is skipped or renamed without saying so.
- A hostile server cannot write outside the chosen local folder, exhaust memory or freeze the app.

## Non-goals

- No legacy SCP protocol **(owner)**. OpenSSH's own `scp` has used SFTP by default since version 9.0. A server without SFTP gets a clear message.
- No resume, no folder sync.
- No editing of remote files, no permission or owner changes (**call**).
- No dragging from the panel out to the desktop (**call**: Tauri offers no portable way).
- The panel does not follow the terminal's current directory (**call**: it would need changes to the server's shell).
- No copy between two servers, no file transfer for RDP tabs.
- Accounts that offer SFTP but no shell still cannot connect (the session needs its shell, as today).

## Anti-goals

- A user who cannot tell how to get a file across.
- A half-written file left under a real file name, or a file silently replaced.
- A local path named by the webview.

## Approaches

**SCP or SFTP** (owner chose A):

| | Choice | Trade-off |
|---|---|---|
| A | SFTP only | Servers without SFTP get a message. Smallest, safest. |
| B | A plus legacy SCP for copying | Copy by typed path only (SCP cannot list, rename or delete); own protocol code and hostile-server tests. |
| C | A plus legacy SCP with a file list built from `ls` | Breaks between systems; command quoting becomes a security surface. |

**Speaking SFTP** (owner accepted 1):

1. `russh-sftp` (Apache-2.0), only its low-level `RawSftpSession`, with our own limits and transfer engine. Little protocol code; limits stay ours.
2. An own minimal client: full control, much more code to get right.
3. The system's `sftp`/`scp` programs: ruled out (second login, vault secrets given to another process, text parsing).

**Connection:** a second channel on the tab's SSH connection (chosen, no second login) against a second connection (isolated, but logs in again, with its prompts).

## Facts this design rests on

Checked on 2026-11-28.

- `russh-sftp` 4.0.0 (published 2026-11-21) works on any `AsyncRead + AsyncWrite` stream and uses russh 0.65.1, our locked version, in its own tests. `client::Config::max_packet_len` (256 KiB) is checked before a packet is allocated. Its high-level `SftpSession::read_dir` collects entries without a limit, so it is **not** used. Its default request timeout is 10 s. File names are kept as bytes (`SftpString`) **only with the non-default feature `raw-string`**; without it they are decoded lossily. fernjo enables the feature. Whether its dependencies pass `cargo deny` is not yet checked: the first task does that, and a failure sends the design back to the owner.
- russh 0.65.1 awaits delivery of channel data inside the connection's task (`client/encrypted.rs`, `CHANNEL_DATA`). A channel nobody reads therefore stalls the **whole connection**. While the terminal's flow control holds output back, SFTP replies wait too.
- `russh-sftp` on its own can stall that connection: its writing task does not watch for cancellation while a write waits for SSH window. If its reading task has ended (a bad or oversize packet), the stream stays alive and unread, the window update the write waits for is never processed, and the terminal freezes. It hands out no task handles. See **Channel** for the remedy.
- `Session` today hands the russh handle to the `pump` task. Opening a channel from inside `pump`'s loop would deadlock when shell output is waiting, so the open must run while the shell channel keeps being drained.
- The SSH test container already serves SFTP (`Subsystem sftp internal-sftp`, OpenSSH 10.3).

## What the user sees

```
┌ web-01 ● ┬ db-02 ● ┬──────────────────────────────── [Files] ┐
│ $ tail -f app.log          ┃ ‹ Up  ⟳   /var/www/site        │
│ ...                        ┃ [Upload…] [Download] [New folder]│
│                            ┃ Name           Size    Modified │
│                            ┃ 📁 assets                11-20  │
│                            ┃    index.html  4.1 KB    11-27  │
│                            ┃    Drop files here to upload    │
│                            ┃─────────────────────────────────│
│                            ┃ Upload 3 items   ███░░ 62% [✕]  │
└────────────────────────────┴─────────────────────────────────┘
```

The icons in the sketch are placeholders; the UI uses its own `Icon` set and the tokens, following `DESIGN.md`.

## Design

### Parts

- `crates/fernjo-ssh`, new module `sftp/` (no Tauri): the client over `RawSftpSession` with the listing limits, remote path handling, the local name rules, and the download, upload and delete engines with progress, cancel and overwrite questions. `Session` gains a way to open the SFTP channel.
- `src-tauri`: per session the current listing and the job queue; `sftp_commands.rs`; the drop handling.
- `ui/`: `FilesStore` (view state only), the panel and the transfer list.

### Channel

The SFTP channel opens the first time the panel is opened on a connected tab: a session channel, subsystem `sftp`, both bounded by the connect timeout. One per session; if it ends while the connection lives, the next panel action opens it again. A refused subsystem answers `sftp_unavailable`: "This server does not offer file access (SFTP)." So does a server that accepts the subsystem and then ends the channel, or sends something else, instead of the SFTP greeting (no `sftp-server` program, a shell startup file that prints); a greeting that does not come answers `sftp_timeout` (**call**).

`russh-sftp` never gets the SSH channel itself. It talks to an in-memory pipe, and two tasks of fernjo's copy between the pipe and the channel. fernjo can stop both at any moment; stopping them releases both halves of the channel, so the connection never waits for a reader that is gone. They are stopped when the SFTP client reports its session as ended, on a timeout, when the SFTP channel is closed and when the session ends (**call**).

Request timeout 60 s (**call**). A timeout counts as a lost SFTP channel: the channel is torn down and every job of the session ends. The next action opens a new one.

Added while building (**call**): the copying is one task that runs both directions, so both stop at once. Data that `russh-sftp` does not take within 5 s stops it (the terminal can stand still that long after a bad packet). A listing that meets a silent server ends first with `listing_failed`, because its own 60 s started earlier; the channel counts as lost when a later request times out.

### Remote paths and listings

Rust keeps the listing the panel shows: a listing id, the folder as bytes and the entries. The webview addresses entries as (listing id, index); an id that is no longer current answers `listing_stale` and the panel reloads. So names that are not UTF-8 keep working.

Moving around: open an entry, up, a breadcrumb step, refresh, or a typed path (**call**: the one place where the webview sends a remote path; UTF-8, at most 4096 bytes, no NUL; a relative path starts at the shown folder). The panel starts in the folder the server reports for `.` (the home folder).

Reading a folder for the panel:

- At most 10 000 entries; beyond that the panel says that only the first 10 000 are shown.
- Names longer than 1024 bytes, and names containing `/` or NUL, are left out and counted in a notice. `.` and `..` are ignored. The server's `longname` is ignored.
- All names of one listing together at most 4 MiB; 100 empty replies in a row end the read with an error; the whole read ends after 60 s. A new navigation cancels a running read.
- Names are shown with control characters and bidirectional override characters replaced by a visible mark (**call**).
- A path that cannot be listed because it is not a folder says so; that costs one more request after the failure (**call**).
- Shown per entry: kind (folder, file, link, other), name, size, modification time. Hidden files are always shown (**call**). Sorting is done in the UI, folders first.

### New folder, rename, delete

- A new name must be non-empty, at most 255 bytes, without `/` or NUL, and not `.` or `..`.
- Rename never replaces: an existing target answers `name_exists` (checked before the request, because servers differ).
- Delete asks first and names what goes ("Folders are deleted with everything inside. This cannot be undone."). It runs as a job with progress and cancel and never follows a link (it removes the link). It walks everything first, under the job limits below, and only then deletes, from the inside out. What was already deleted stays deleted.
- Every job that walks the server asks about each folder itself, without following links, before it opens it, because some servers list a link by what it points to (**call**; one more request per folder). A folder that could not be read completely is not removed.

### Transfers

- One queue per session; **one job runs at a time** (**call**), at most 100 waiting. Within a file about 16 requests of 32 KiB are in flight, so a job holds a few MiB at most.
- A job is one user action. It first walks the source, then acts. The walk reads each folder completely (the panel's 10 000-entry limit does not apply) and is bounded for the whole job: 100 000 items, 64 levels and 16 MiB of name bytes (**call**). Above any of these the job is refused before anything is written or deleted. Names the walk has to leave out (too long, `/` or NUL) are named in the report; a folder that holds one cannot be deleted and says so. Progress: bytes and files done and total, the current name; at most four updates a second.
- A failed item (for example "permission denied") is noted and the job goes on. A lost connection, a lost SFTP channel or a request timeout ends every job. A job's report keeps at most 100 lines and counts the rest.
- Cancel works at any point, including while a question is open.

**Overwrite question.** When a file exists at the target, the job pauses and asks: Replace, Skip, Replace all, Skip all, or cancel the job. Existing folders are merged without a question. A file where a folder must go, or the reverse, fails that item.

"Replace all" answered to a question about a plain file does not cover a file behind a link: the first such file asks again (**call**; it can be anywhere on the server). "Skip all" covers everything.

**Download.** Each download asks for the target folder in a native dialog that starts at the folder used last in this run (**call**: not stored).

- Each file is written to a new temporary file next to its target (`….<16 hex>.fernjo-part`, created exclusively) and renamed into place when complete. Cancel and failure remove it. A crash can leave one behind; fernjo does not sweep the user's folders.
- Links and special files are not followed and not downloaded, whether selected or found inside a folder; the report names them.
- The job refuses to write through a link or junction that already exists in the target folder.
- A file stops with an error when the server sends more than its announced size plus 64 MiB, more than was asked for, or an empty data reply.
- A file that ends **before** its announced size fails ("the file changed or the server stopped early") and is not renamed into place (**call**). A server that announces no size is believed at the end of file, up to 64 MiB.
- File modes and times are not copied (**call**).
- Each file is also asked about, without following links, right before it is opened, so a link listed as a file is not downloaded, and the announced size is the current one (**call**).
- On Unix the temporary file is open to its owner only while it is written. A local file that is replaced keeps its permission bits (never setuid, setgid or sticky); a new one gets the usual default. Nothing is copied from the server (**call**).
- The data is flushed to the disk before the file takes its name (**call**).

**Local names.** Every name from the server passes one pure function, per platform:

| Case | Result |
|---|---|
| empty, `.`, `..`, containing `/` or NUL | refused |
| control characters | replaced by `_` |
| Windows: `< > : " \ \| ? *`, trailing dot or space | replaced by `_` |
| Windows: reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, `COM¹²³`, `LPT¹²³`, `CONIN$`, `CONOUT$`, with or without extension) | prefixed with `_` |
| not valid UTF-8 | Linux keeps the bytes; Windows and macOS replace them |
| longer than the platform allows | skipped |
| two names of one job that mean the same file to this file system (equal, differing only in letter case on Windows and macOS, or only in Unicode form on macOS) | the later one gets ` (2)`, ` (3)`, …; such a number only ever takes a free name: what is already there under it is passed over to the next number, never asked about, replaced or merged into (**call**: the server did not send that name) |
| direction override and isolate characters U+202A–U+202E and U+2066–U+2069 (the marks U+061C, U+200E and U+200F stay) | replaced by `_` (**call**: a name must not pose as another file type) |
| an entry already there whose name on disk differs from the wanted one by more than letter case (macOS: or Unicode form), for example a Windows 8.3 short name | never replaced or merged into: the download gets the next free ` (n)` name and a report line; if the folder cannot be read to find that out, the item fails (**call**) |

A job never replaces a file it wrote itself, also after "Replace all": it recognises its own files by what the file system reports, not only by comparing names (**call**).

Changed and skipped names appear in the report.

**Upload.** Sources come from a native dialog ("Upload files…" or "Upload folder…", two entries because Windows has no dialog for both) or from a drop. The target is the folder the panel showed when the action started.

- Each file is written to a new temporary name on the server (`<name>.<16 hex>.fernjo-part`, shortened to fit, opened exclusively) and renamed into place after every write is acknowledged and the file is closed. Replacing uses `posix-rename@openssh.com` where the server offers it, else remove then rename (not atomic; recorded as a limit).
- A replaced file keeps its permission bits. Owner and group may change (limit). New files and folders get the server's defaults.
- Existing targets are examined without following links. Where a file goes and a link to a file is there, the file the link points to is replaced, and the question says so (**call**: what `scp` does).
- Every other link in the way fails the item and says why (**call**): a link where a folder goes (a folder upload never writes through a link; the user can open the link and upload into it), a link to a folder where a file goes, and a link that points nowhere.
- A folder that refuses new files fails the item with a message that says why; fernjo does not fall back to writing over the original (**call**).
- Cancel and failure remove the temporary file. If the connection is gone it stays, and the report names it.
- The temporary file of a replacement is opened with the owner's bits of the old file only; its permission bits (never setuid, setgid or sticky, since M17; the report says when one was dropped) are set after the last write and before the close (**call**). A temporary name is never a Windows device name.
- A name the server does not list in the folder, although it finds something under it (letter case, Unicode form, short names), is never replaced, merged into or asked about: the item gets ` (n)` and a report line. A numbered upload name only ever takes a free name. If the folder cannot be listed, an existing item fails (**call**).
- What was approved is looked at again right before the rename (same type, size, permissions and time); something else there is decided again, which may ask, at most three times. After a question, the folders between the target folder and the item are checked again to be real folders (**call**).
- Without `posix-rename`, removing and renaming run in a task of their own, so a job that is dropped between them still finishes both (**call**).
- Inside a local folder, links are not followed (reported). A link chosen or dropped directly is followed (**call**). Only regular files and folders are read.

### Session lifetime

- Files state belongs to the session. Closing the tab, a lost connection, the end of the shell, a page reload and quitting the app end every job and remove local temporary files. Remote temporary files are removed where the connection still allows it.
- Quit, restart and update install wait for that clean-up, at most 2 s (**call**). After a crash, and after a quit from the macOS Dock, a log out or a shutdown (which end the app without any event), temporary files can stay behind.
- Closing a tab with a running or waiting job asks first (**call**).
- Quit and restart wait when the app exits, an update install after it has begun and before it replaces the files; the close dialog itself does not block (**call**). A job whose channel closes while it waits for an answer ends as failed.
- A shell that ends while a job is unfinished does not count as a clean end, so "Close the tab when the shell exits" keeps the tab and the user sees what was cut off (**call**). Rust decides this, as it does today.
- After a disconnect the finished and failed jobs stay listed. After a reconnect the panel, if open, reloads the folder it showed.

### Webview surface

Commands (they count in the three-places rule and the no-secret guard): open the panel's channel, navigate, new folder, rename, delete, download, upload (dialog), upload dropped, cancel a job, answer an overwrite question, clear finished jobs. **No command takes a local path.** Downloads and dialog uploads open the dialog in Rust. In debug builds `FERNJO_DIALOG_FILE` replaces these dialogs, as it does for import and export.

Job snapshots travel on the session's existing channel as a new event kind. The ack flow control of the terminal does not apply: file bytes never reach the webview; the limits above bound the transfers. This replaces the roadmap's "same flow control and input budget as the terminal" and is recorded as a scope change.

**Drop.** Rust takes the paths from the window's drag-and-drop event and keeps one pending drop (consumed once, gone after 30 s and on a page load). Only absolute paths count as files, because Linux passes a dropped link that names no file on as a relative "path"; a drop with none is ignored (**call**). It tells the UI the drop's id, the number of items and the position. Tauri calls the position physical, but only Windows reports physical pixels; macOS and Linux report logical ones, so Rust converts per platform before it tells the UI. The UI accepts it only when the position lies on the file panel of the visible tab, and then names that tab, listing and drop id. A drop anywhere else does nothing. Limits: Tauri also delivers its own drag events, with paths, to the webview; and a compromised page could send a pending drop to another folder or connected tab. Neither lets it choose a local file the user did not drop.

### UI

- **Files** is a labelled button at the right end of the tab strip, enabled for a connected SSH tab; shortcut Ctrl+Shift+E, Cmd+E on macOS, listed in Settings (**call**).
- The button and the shortcut also work on a disconnected SSH tab whose panel is open, so it can be closed (**call**).
- The panel sits right of the terminal, resizable with `Splitter` (width kept with the other layout sizes; it never leaves the terminal less than a usable minimum). Open or closed is per tab and not stored (**call**).
- Header: Up, Refresh, the path (breadcrumb, click to type), Upload…, Download, New folder.
- List with Name, Size, Modified, sortable. Selection as in the tree (click, Ctrl or Cmd+click, Shift+click and Shift+arrows).
- Double-click or Enter opens a folder (or a link to one) and downloads a file (**call**). Keys in the list: arrows, Backspace (up), F2, Delete, F5, Ctrl or Cmd+R (refresh), Ctrl or Cmd+A. A held Enter acts once, and a tab has one download or upload dialog at a time (**call**). Context menu with the same actions. Plain Ctrl+letter keeps belonging to the shell while the terminal has the focus.
- Transfer list below the file list: what, progress, cancel, the report, "Clear finished". A job with an open overwrite question says that it waits for an answer.
- The overwrite question opens as a dialog in the middle of the window, also while the panel is closed or another tab is in front; it names the file, the tab and the transfer. One question at a time, the one that has waited longest. While it is open the rest of the window waits (owner, 2026-11-29: at the foot of the panel it was too easy to miss).
- An action on entries carries the listing id they were chosen in, so an old index is never applied to a newer listing. While a rename or new-folder dialog, the delete confirmation or a menu is open, the panel does not refresh by itself (**call**).
- The dialog starts on Skip only when the focus was in the panel of the tab that asks (not in a text field) or on an answer already; otherwise no button has the focus, so that an Enter or Space meant for the shell answers nothing, and the first Tab reaches Skip. Escape does nothing, a held Enter and the second click of a double click are ignored (**call**). Since M17: for 0.7 s after a question appears nothing answers it and every key starts the 0.7 s again, except Enter or space on Skip for a user who was at the asking panel (**call**).
- F5, Ctrl+R and, on macOS, Cmd+R, with or without Shift, do not reload the app anywhere outside a terminal or a remote desktop, with or without a panel. A remote desktop keeps the keys; a terminal keeps F5 and Ctrl+R, while Ctrl+Shift+R and Cmd+R, which give it no input, are blocked there too. F5 in the panel and its menu refreshes, as does Ctrl or Cmd+R in the list (**call**).
- A tab with a transfer that waits or runs shows a small mark, another one while a question waits for an answer; the Files button shows it too while the panel of the tab in front is closed. The mark takes no focus (**call**).
- Errors are sentences that say what to do next. An answer or cancel for a question or transfer that is gone already is not shown as an error (**call**).

### Limits

| What | Limit |
|---|---|
| SFTP packet | 256 KiB |
| Entries per listing | 10 000 |
| Name bytes: one / one listing | 1024 / 4 MiB |
| Remote path | 4096 bytes |
| Listing read | 60 s, 100 empty replies in a row |
| Items and depth of one job | 100 000, 64 |
| Running / waiting jobs per session | 1 / 100 |
| Name bytes of one job's walk | 16 MiB |
| Request timeout | 60 s |
| Requests in flight per file | about 16 × 32 KiB |
| Report lines per job | 100 |
| Download above the announced size | 64 MiB |
| Waiting for clean-up on quit | 2 s |

### Testing

- **Hostile server without a container:** an in-process fake SFTP server over an in-memory stream (runs on Windows CI too): huge and endless listings, hostile names, oversize packets, too much, too little and empty data, stalled replies, a connection cut mid-transfer, names that are not UTF-8.
- **The stall:** over a real SSH channel, a bad packet arrives while an upload waits for window; the terminal still answers and closing frees every task.
- **Memory:** a counting-allocator test binary, as in the other crates, pins the peak for a listing far above the cap and for a large transfer.
- **Local names:** the pure function is tested for all platforms on every platform.
- **Against the test container:** file and folder round trip with equal checksums, rename, delete, new folder, replace keeping the mode, cancel leaving nothing behind, connection drop, and a terminal that still answers during a transfer.
- **App and UI:** command tests, both guards, a check that no command takes a local path, drop expiry, the close question, the clean-end rule; component tests for the panel and the store.
- **By hand (owner):** browse, download, upload and drop on Windows, macOS and Linux against a real server. The drop position on macOS and Linux can only be confirmed this way.

### Documentation

`Docs/DECISIONS.md`, `CLAUDE.md`, `README.md`, `CHANGELOG.md` `[Unreleased]` (short, for users).

## Left to the builder

Module layout inside the parts, the shape of the internal pipeline, the wire types, exact UI texts and sizes, and the order of work.
