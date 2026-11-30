# M15: export to the mRemoteNG format (design)

Date: 2026-11-28. Milestone 15 in [`Docs/roadmap.json`](../../roadmap.json).

Marks: **(owner)** = chosen by the owner in the design talk, or proposed there and accepted. **(call)** = decided while writing this document; the owner may overrule it. Everything not marked comes from the roadmap entry or from how fernjo already works.

## Intent

The owner wants to be able to go back to mRemoteNG, or to hand a tree (or part of it) to someone who uses it. fernjo writes a `confCons.xml` (ConfVersion 2.6) that mRemoteNG 1.76 opens, in which every connection behaves as it does in fernjo, as far as the format allows. Whatever cannot be carried over is named in a report; nothing is dropped silently.

## Goals

- Export the whole tree or one chosen folder.
- Without passwords (default) or with passwords under a master password.
- Keep inheritance: folder values stay on folders and children inherit them.
- `import(export(tree))` resolves every connection to the same values.
- A file fernjo writes is a file fernjo can read again.

## Non-goals and anti-goals

- No other format versions (no 2.5 or older, no 2.7 or newer).
- No full-file encryption: passwords are encrypted one by one, names and hosts stay readable (**call**).
- No private keys, no quick connect targets, no vault notes.
- No context menu entry on folders; the export lives in the "Import, export & backup" dialog (**call**).
- No preview step: the report is shown after the file is written (**call**).
- Anti-goals: a file in which a connection silently behaves differently; a secret that reaches the webview, a report, an error or a `Debug` output; code or fixtures copied from mRemoteNG (GPL).

## Facts about the format

From the loader of mRemoteNG at tag `v1.76.20` (read, not run; the writer side was not read) and from `crates/fernjo-import/tests/fixtures/owner-confCons.xml`, a file mRemoteNG itself wrote.

- There is **no attribute for clipboard redirection** and none for an SSH keepalive.
- A **direct child of the root does not inherit**: mRemoteNG switches its inherit flags off on load, so it uses its own attribute values.
- Further down, an `Inherit*="true"` flag makes the node take its parent's value; the node's own stored value is ignored. `Name` and `Hostname` are never inherited.
- A missing `Name`, `Protected`, `FullFileEncryption`, `EncryptionEngine`, `BlockCipherMode` or `KdfIterations` on the root, `Type` on a node, or `Expanded` on a folder aborts the load. Other missing or unparsable attributes leave a connection partly loaded.
- If `Protected` decrypts with the default key `mR3m` to `ThisIsNotProtected`, the file opens without a prompt; otherwise mRemoteNG asks for the password.

  **Decided during implementation** (the source of `v1.76.20` was read again for the final review, still not run): mRemoteNG saves the word `ThisIsProtected` there when the file has a password of its own, and `ThisIsNotProtected` under `mR3m` when it has none; when loading, it accepts a typed password on any successful decryption of `Protected`. So the export writes `ThisIsProtected` under a master password, and the importer, which accepted only `ThisIsNotProtected` and therefore refused such a file as a wrong key, accepts either word.
- `Resolution`: `FitToWindow`, `Fullscreen`, `SmartSize`, or `Res800x600`, `Res1024x768`, `Res1152x864`, `Res1280x800`, `Res1280x1024`, `Res1366x768`, `Res1440x900`, `Res1600x900`, `Res1600x1200`, `Res1680x1050`, `Res1920x1080`, `Res1920x1200`, `Res2048x1536`, `Res2560x1440`, `Res2560x1600`, `Res2560x2048`, `Res3840x2160`.
- `Colors`: `Colors256`, `Colors15Bit`, `Colors16Bit`, `Colors24Bit`, `Colors32Bit`.
- No length limits were found in the loader.
- Encrypted values: `base64(salt[16] || nonce[16] || ciphertext || tag[16])`, AES-256-GCM with the salt as associated data, key = PBKDF2-HMAC-SHA1 over the UTF-8 password with the root's `KdfIterations` (as `mremoteng/crypto.rs` decrypts it).

  **Corrected after the first run against mRemoteNG** (2026-11-28): the password is taken with one byte per character, not as UTF-8, and a character above U+00FF cannot be used. The export refuses such a master password. See `Docs/DECISIONS.md` "M15: the bytes of an mRemoteNG file password".

## Approaches

**What can be exported.** A: always the whole tree (simplest, but handing it over hands over everything). B: the whole tree or one folder (small extra work). **(owner)** chose B.

**Inheritance.** A: keep it, with inherit flags wherever mRemoteNG then arrives at fernjo's value. B: write every item's final values with inheritance off (simpler, but folder edits in mRemoteNG reach nothing, and a re-import shows a different tree). **(owner)** chose A.

**Code shape.** A: two steps, mirroring the import: a pure step turns the tree into an export model plus report, a second step encrypts and writes XML. B: one walk that writes XML directly (less code, but mapping, report and crypto tangle and are hard to test). **(owner)** accepted A.

## Design

### Parts

- `crates/fernjo-import`, `mremoteng/`: the mapping (pure) and the writer (`write.rs`), plus `encrypt` next to `decrypt` in `crypto.rs`. No Tauri, no I/O on app data. Salt and nonce are fresh random bytes for every value.
- `src-tauri/src/import_commands.rs`: the command, the save dialog, the vault and store access.
- `ui/`: a row in the Export section of the dialog and its report. Presentation only.

Input to the mapping: the tree, the chosen folder (or none) and, with passwords, the vault entries the exported nodes resolve to. Secrets stay in secrecy types, are copied out under the vault and store locks (in that order), and the locks are released before any key derivation. They are dropped (zeroized) when the call ends.

### What a node resolves to

The value written for a node is what fernjo would use when connecting (`connect_plan.rs`):

| Field | Without passwords | With passwords |
|---|---|---|
| Username | effective tree setting | effective tree setting, else the effective credential's username (blank counts as unset) |
| Domain | effective tree setting | the effective password credential's domain (if valid), else the effective tree setting |
| Port | effective setting, else the protocol default | same |
| Resolution, colour depth | effective setting, else Fit and 32 | same |
| Password | empty | the effective credential's password |

The same formulas apply to folders and to both protocols (fernjo ignores the domain for SSH, so writing it there changes nothing), with one exception for a **private-key** credential: it never supplies a domain, and it supplies its username only to SSH connections and folders, because fernjo does not read a key entry for RDP (**call**). Without passwords the vault is never read, whether locked or not; connections that have a credential in effect are named in the report, because a username or domain stored only there is missing from the file **(owner)**.

### Inheritance rule

For username, domain, port, resolution and colour depth, a node gets `Inherit…="true"` exactly when it sets nothing locally in the tree for that field **and** its value (table above) equals its parent's value. Above the top level the "parent value" counts as unset: empty username and domain, the node's own default port, resolution and colour depth. So the same rule covers direct children of the root, where mRemoteNG ignores the flag.

The attribute always holds the node's value, also when the flag is on.

Password: `InheritPassword="true"` exactly when the node sets no credential itself; `Password` is written only on a node that sets one (and only with passwords). All other `Inherit*` flags are `false`.

A **folder** has a `Protocol` and a `Port` too. With a port set (locally or above) it carries that port. With none, it carries the default shared by the connections below that have no port set anywhere: `SSH2` and 22 if they are all SSH, otherwise `RDP` and 3389 **(call)**. Without that, every SSH connection in an ordinary SSH folder would get an explicit port 22.

Remaining effect, accepted **(owner)**: where mRemoteNG cannot express "unset" (for example an SSH and an RDP connection without any port in one folder), a default is written out and comes back as an explicit setting on re-import. The effective values stay equal.

### Chosen folder

The folder becomes the only child of the root. Settings it inherits from above are treated as set on the folder itself (username, domain, port, resolution, colour depth, credential; keepalive and clipboard for the report). Since M17: an inherited credential only when a connection in the folder is in effect using it (**call**). Nothing else from outside the folder is exported. An id that is not a folder is refused.

### Attributes

The writer emits the full attribute set of `owner-confCons.xml` on every node, in its order, with fixed default values for everything fernjo has no setting for (gateway and VNC fields empty or default, redirections off). Mapped: `Name`, `Type` (`Container` / `Connection`), `Descr`, `Id` (the fernjo node id), `Username`, `Domain`, `Password`, `Hostname`, `Protocol` (`SSH2` / `RDP`), `Port`, `Resolution`, `Colors`. Folders also get `Expanded="false"`. `PuttySession` is `Default Settings`. Tree order is kept.

Root: `mrng:Connections` with `xmlns:mrng="http://mremoteng.org"`, `Name="Connections"`, `Export="false"`, `EncryptionEngine="AES"`, `BlockCipherMode="GCM"`, `KdfIterations`, `FullFileEncryption="false"`, `Protected`, `ConfVersion="2.6"`. UTF-8.

Resolution: Fit becomes `FitToWindow`; a fixed size in the list above becomes `ResWxH`; any other fixed size becomes `FitToWindow` and is reported on the node that sets it. Colour depth 16, 24, 32 become `Colors16Bit`, `Colors24Bit`, `Colors32Bit`.

### Text safety

Every value goes through the writer's escaping; no XML is built by pasting strings together. `&`, `<`, `>`, quotes, tab, line feed and carriage return are escaped so that they survive a parser. Control characters and the layout controls that the importer removes, and code points XML does not allow, are left out (newlines and tabs are kept in descriptions) and the node is reported. Passwords are encrypted as they are.

### Passwords and protection

| | Without passwords (default) | With passwords |
|---|---|---|
| Key | `mR3m` | the master password, as typed (no Unicode normalisation, like the importer) |
| `KdfIterations` | 1000 | 10000 **(owner)** |
| Vault | not read | must exist and be unlocked |
| File mode on Unix | default | owner only |

The master password needs at least 12 characters, counted as Unicode characters **(owner)**; it is checked in Rust, typed twice in the dialog and never stored.

A **private-key** credential and a **dangling** reference give an empty password and a report line. A missing vault is refused like a locked one (unlike the backup export, which accepts it).

### What fernjo cannot read back

mRemoteNG can express "empty, not inherited"; fernjo treats a blank setting as unset. So on re-import a node picks up its folder's value where the file gives it none of its own:

- an empty username or domain, not inherited, under a parent with a value (for example a credential without a username below a folder whose credential has one);
- an empty password on a node with a private-key or dangling credential below a folder with a password.

The file is correct for mRemoteNG. The export reports each such node ("fernjo would take the folder's value when importing it"), and the round-trip comparison excludes exactly these cases **(call)**.

### Limits

So that fernjo can read every file it writes **(call)**; the password limit is **(owner)**. Each refusal names the limit and suggests exporting a folder, and writes nothing:

| Limit | Value | Source |
|---|---|---|
| Stored passwords in one file | 1999 | the importer's 20 000 000 iteration budget at 10000 rounds, one check included |
| Nesting in the file (folders and connections alike) | 59 levels | `MAX_DEPTH` of the reader (fernjo trees allow 60) |
| File size | 32 MiB | `MAX_FILE_BYTES`; at about 3 KB per node roughly 10 000 nodes |

A name, user name, domain, host, description or password longer than the reader accepts is written in full (mRemoteNG has no such limit) and reported as "fernjo would shorten or drop it when importing".

**Decided during implementation:** the mapping counts, for every node, the least it takes in the file (its fixed attributes) besides its text, and refuses with the size limit as soon as that sum exceeds 32 MiB. A far too large tree is thereby never planned in full and is refused before the save dialog; only the exact size is left to the writer.

### Report

Shown in the dialog with the file name, capped and shaped like the import report (aggregate lines first, then lines per node; names and paths only, never a secret):

- counts: folders, SSH, RDP, passwords written;
- credentials left out (export without passwords);
- private keys, dangling references;
- nodes fernjo would read back differently (see above);
- keepalive and clipboard settings: every node that sets one itself (there is no attribute);
- resolutions without an equivalent;
- removed characters and over-long values.

The roadmap phrase "report in the dialog and in the file name" is read as: the dialog shows the report together with the name of the saved file; nothing about the report goes into the file name **(call)**.

### Command and file

`export_mremoteng` takes an optional folder id and an optional master password (present means "with passwords") and returns the file name and report, or nothing when the save dialog was cancelled. It follows `export_backup`: a precheck (password length, vault state, folder, the depth and password-count limits) before the dialog opens, the work on a blocking thread, the same checks again while writing. The plain function behind it takes a path and is never a command. It uses `ensure_export_target_allowed`, `fernjo_fs::write_atomic` without `.bak`, `FERNJO_DIALOG_FILE` in debug builds, and counts in the three-places rule and the no-secret guard. Default file name `fernjo-mremoteng-YYYY-MM-DD.xml`, filter XML.

### Dialog

In the Export section: "Export for mRemoteNG" opens a small form with the scope ("All connections" or one folder, listed by path), "Include passwords" (off), and with it two password fields (`autocomplete="new-password"`) and a plain warning that the file is only as safe as its master password, and that names and hosts are readable in either case. A locked vault is presented as the backup export presents it; a missing vault shows the refusal. Passwords are cleared from the form after the call.

### Importer changes

Both are needed for the round trip and also affect imports of ordinary mRemoteNG files.

1. **Domain.** The importer drops a node's `Domain` unless a password carries it, although fernjo has had a domain setting since schema 3. It now sets the node's domain setting from its own non-inherited `Domain` (and still puts it on the credential), and the "domain is not imported" report line goes **(call)**.

   **Decided during implementation:** the entry gets no domain when an RDP connection that resolves to it has a different effective domain from the settings (or none), because the credential's domain would beat the connection's own. See `Docs/DECISIONS.md`, "M15 mRemoteNG export".
2. **Folder resolution and colour depth.** The importer reads these only on RDP connections, so a connection that inherits them from a folder gets the default. A folder now gets its non-inherited value **when an RDP connection below actually inherits it**, directly or through folders that inherit it. An unsupported value is then reported on that folder. Folders whose value nobody inherits stay unset, so a real mRemoteNG file, whose folders all carry some value, does not fill the tree with settings **(call)**.

## Verification

- **Round trip** (Rust): export, read and map with the importer, compare tree shape, order, names, descriptions, hosts, protocols and, per connection, the effective port, username, domain, resolution, colour depth and password; nested folders, inheritance at several levels, a chosen folder, 59 levels, with and without passwords. Local/unset is also compared in a case where the format can express it.
- Excluded from equality, and covered by report tests: keepalive, clipboard, private keys, resolutions without an equivalent, the cases under "What fernjo cannot read back".
- Importer tests: both importer changes, including a folder value that nobody inherits staying unset.
- **Hostile data:** XML markup, control characters, very long values and the depth limit give a file that the importer and a strict XML parser accept.
- **Limits:** each refused one over, accepted at the limit, nothing written.
- **Independent check:** a cargo example writes an export of a synthetic tree plus the expected values; a new mode of `tools/mremoteng-vectors.cs` (.NET, BouncyCastle) parses the file strictly, checks the required attributes, decrypts `Protected` and every password and compares. Run by hand; CI never runs it.
- No-secret guard, count guard, owner-only mode (Unix, CI).
- **Owner, manual:** the real mRemoteNG 1.76 opens a file with passwords (master password asked, tree right, connections log in) and one without (no prompt); include a non-ASCII password and master password.

## Documents

`Docs/mremoteng-export.md` (mapping, protection, limits), `Docs/DECISIONS.md`, `CLAUDE.md`, a short `CHANGELOG.md` `[Unreleased]` entry, `README.md` where it lists import and export.

## Scope changes to record in the roadmap

Clipboard is reported, not mapped; export of a single folder; the two importer changes; the round trip compares effective values and excludes the named cases; refusals at the re-import limits.

## Left to the builder

XML writing (own escaper or a crate already in the lock file), the types of the export model and report (reusing the import report where it fits), error codes, the layout and wording in the dialog within `DESIGN.md`, how the size limit is enforced without building an unbounded buffer.
