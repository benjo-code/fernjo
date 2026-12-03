# Export to the mRemoteNG Format (M15) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** fernjo writes the whole tree, or one folder, as a mRemoteNG 2.6 `confCons.xml`, optionally with passwords under a master password.

**Architecture:** The import in reverse, in `crates/fernjo-import/src/mremoteng/`: a pure step (`export.rs`) turns the tree and a copy of the needed vault data into an `ExportPlan` plus report, a second step (`write.rs`) encrypts and writes the XML. `src-tauri/src/import_commands.rs` owns the dialog, locks and file; the UI only presents.

**Tech Stack:** Rust (aes-gcm, pbkdf2, sha1, base64, getrandom), Tauri 2, Svelte 5, one .NET 10 script (BouncyCastle) as the independent check.

**Spec:** [Docs/superpowers/specs/2026-11-28-m15-mremoteng-export-design.md](../specs/2026-11-28-m15-mremoteng-export-design.md). Read it with this plan; it holds the format facts and the reasons.

## Global Constraints

- Branch `feature/m15-mremoteng-export`; code, comments, commits and UI texts in English; Conventional Commits; no attribution lines.
- ConfVersion 2.6 only. No full-file encryption, no private keys, no quick connect targets.
- Without passwords: key `mR3m`, `KdfIterations` 1000, the vault is never read. With passwords: `KdfIterations` 10000, master password at least 12 Unicode characters, as typed (no normalisation), vault must exist and be unlocked, owner-only file mode on Unix.
- Limits: 1999 stored passwords, nesting level 59 (every node), file 32 MiB. A refused export writes nothing and names the limit and "export a folder instead".
- Secrets stay in Rust: `SecretString`/`Zeroizing`, never in a response, report, error or `Debug` output. No key derivation while a vault or store lock is held. Lock order vault, then store.
- XML is only produced through the writer's escaping. Nothing is copied from mRemoteNG (GPL).
- No new crate in the lock file (`getrandom` is already there). No new Tauri capability; the UI imports only `@tauri-apps/api/core` and `/event`.
- UI uses only tokens from `ui/src/styles/tokens.css` and follows `DESIGN.md`.
- **Cargo on this machine** runs in the container (native cargo is blocked; never `cargo clean`). Below, `CARGO <args>` means:

```bash
MSYS_NO_PATHCONV=1 docker run --rm -v "d:/VS-Code/fernjo:/src" -v fernjo-target:/target -v fernjo-cargo:/opt/cargo/registry -v fernjo-rustup:/opt/rustup fernjo-dev bash -c "cd /src && export CARGO_TARGET_DIR=/target CARGO_HOME=/opt/cargo && cargo <args>"
```

## Review Focus

1. The vault auto-locks while the save dialog is open: a clear vault error, no file (Task 5).
2. The chosen folder disappears (a sync run) while the dialog is open: `export_no_such_folder`, no file (Task 5).
3. A refused export onto an existing file, for example the owner's own `confCons.xml`, leaves it byte for byte (Task 5).
4. Umlauts, CJK and emoji in names, passwords and the master password survive writing and reading (Task 4).
5. An empty tree or empty folder gives a valid file that imports as empty (Task 4).

---

### Task 1: Importer keeps domains and inherited folder display settings

**Files:**
- Modify: `crates/fernjo-import/src/mremoteng/map.rs` (`settings`, `rdp_display`, `convert_in`)
- Test: `crates/fernjo-import/tests/map.rs`
- Modify: `Docs/roadmap.json`, `Docs/ROADMAP.md` (status `in-progress`)

**Interfaces:**
- Consumes: `RawNode`, `Inherit`, test helpers `run`, `folder`, `ssh`, `conn`, `pw`, `inheriting`, `children`.
- Produces: imported nodes carry `Settings.domain`; folders carry `rdp_resolution` / `rdp_color_depth` when inherited from. Task 4's round trip relies on both.

- [ ] **Step 1: Set M15 to `in-progress`** in `Docs/roadmap.json`, run `dotnet run tools/roadmap.cs -- generate`.

- [ ] **Step 2: Write the failing tests.** Replace `domain_without_password_is_partly_mapped` and add:

```rust
#[test]
fn domain_without_password_becomes_the_domain_setting() {
    let mut n = ssh("a");
    n.domain = "CORP".to_owned();
    let p = run(vec![n]);
    assert_eq!(children(&p.folder)[0].settings.domain.as_deref(), Some("CORP"));
    assert!(p.report.partial.is_empty());
}

#[test]
fn a_domain_with_a_password_is_on_the_setting_and_on_the_entry() {
    let p = run(vec![pw(ssh("a"), "u", "CORP", "x")]);
    assert_eq!(children(&p.folder)[0].settings.domain.as_deref(), Some("CORP"));
    assert_eq!(p.entries[0].entry.domain.as_deref(), Some("CORP"));
}

#[test]
fn an_inherited_domain_stays_unset() {
    let mut n = inheriting(ssh("a"));
    n.domain = "CORP".to_owned();
    assert_eq!(children(&run(vec![n]).folder)[0].settings.domain, None);
}

fn rdp_inheriting_display() -> RawNode {
    let mut n = conn("r", "RDP", "h");
    n.inherit.resolution = true;
    n.inherit.colors = true;
    n
}

fn displaying(mut n: RawNode, resolution: &str, colors: &str) -> RawNode {
    n.resolution = resolution.to_owned();
    n.colors = colors.to_owned();
    n
}

#[test]
fn folder_display_settings_are_read_when_an_rdp_child_inherits_them() {
    let f = displaying(folder("F", vec![rdp_inheriting_display()]), "Res1920x1080", "Colors16Bit");
    let p = run(vec![f]);
    let f = &children(&p.folder)[0];
    assert_eq!(f.settings.rdp_resolution, Some(RdpResolution::Fixed { width: 1920, height: 1080 }));
    assert_eq!(f.settings.rdp_color_depth, Some(16));
    assert_eq!(children(f)[0].settings.rdp_color_depth, None);
}

#[test]
fn folder_display_settings_nobody_inherits_stay_unset() {
    let own = displaying(conn("r", "RDP", "h"), "FitToWindow", "Colors32Bit");
    let mut shell = ssh("s");
    shell.inherit.resolution = true;
    shell.inherit.colors = true;
    for kids in [vec![own], vec![shell], vec![]] {
        let p = run(vec![displaying(folder("F", kids), "SmartSize", "Colors256")]);
        let f = &children(&p.folder)[0];
        assert_eq!((f.settings.rdp_resolution, f.settings.rdp_color_depth), (None, None));
        assert!(!p.report.partial.iter().any(|l| l.path == "F"));
    }
}

#[test]
fn display_inheritance_passes_through_an_inheriting_folder() {
    let mut mid = folder("M", vec![rdp_inheriting_display()]);
    mid.inherit.resolution = true;
    mid.inherit.colors = true;
    let p = run(vec![displaying(folder("F", vec![mid]), "FitToWindow", "Colors24Bit")]);
    let f = &children(&p.folder)[0];
    assert_eq!(f.settings.rdp_color_depth, Some(24));
    assert_eq!(children(f)[0].settings.rdp_color_depth, None);
}

#[test]
fn an_inherited_unsupported_folder_value_is_reported_on_the_folder() {
    let p = run(vec![displaying(folder("F", vec![rdp_inheriting_display()]), "SmartSize", "Colors256")]);
    for needle in ["resolution \"SmartSize\"", "colour depth \"Colors256\""] {
        assert!(find(&p.report.partial, "F", needle).is_some(), "{needle}");
    }
}
```

- [ ] **Step 3: Run** `CARGO test -p fernjo-import --test map`. Expected: the new tests FAIL.

- [ ] **Step 4: Implement.** In `settings`, set `s.domain` from `own_domain` (still passed to `entry_for`) and delete the "is not imported (no password to attach it to)" line. Give `rdp_display` two flags (read resolution, read colours); for a folder a flag is true when some child that inherits that field is an imported RDP connection, or is a folder that inherits it and satisfies the same condition (recursive over `raw.children`, a helper `fn inherited_below(raw: &RawNode, field: fn(&Inherit) -> bool) -> bool`; a child with `clipped.protocol` is not RDP). The folder's own `Inherit*` flag still leaves it unset.

- [ ] **Step 5: Run** `CARGO test -p fernjo-import` and `CARGO test -p fernjo-app`. Expected: PASS (adjust expectations elsewhere only where they asserted the removed line or an unset domain, and say which in the commit body).

- [ ] **Step 6: Commit** `feat(import): keep mRemoteNG domains and inherited folder display settings` (map.rs, the tests, both roadmap files).

---

### Task 2: Encrypting mRemoteNG values

**Files:**
- Modify: `crates/fernjo-import/src/mremoteng/crypto.rs`, `file.rs` (use the shared marker), `crates/fernjo-import/Cargo.toml` (`getrandom.workspace = true`)

**Interfaces:**
- Produces: `pub const PROTECTED_PLAINTEXT: &str = "ThisIsNotProtected";`
  `pub enum EncryptError { Iterations, Random, Cipher }` (thiserror)
  `pub fn encrypt(plaintext: &str, key: &SecretString, iterations: u32) -> Result<String, EncryptError>`

- [ ] **Step 1: Failing tests** in `crypto.rs`:

```rust
#[test]
fn encrypt_round_trips_through_decrypt() {
    let k = key("pässwörd-密码-🔑");
    let c = encrypt("Grüße 🔐", &k, 10_000).unwrap();
    assert_eq!(*decrypt(&c, &k, 10_000).unwrap(), "Grüße 🔐");
}

#[test]
fn every_value_gets_its_own_salt_and_nonce() {
    let k = key("mR3m");
    let (a, b) = (encrypt("x", &k, 1000).unwrap(), encrypt("x", &k, 1000).unwrap());
    let (a, b) = (STANDARD.decode(a).unwrap(), STANDARD.decode(b).unwrap());
    assert_ne!(a[..16], b[..16]);
    assert_ne!(a[16..32], b[16..32]);
}

#[test]
fn encrypt_refuses_iterations_the_reader_refuses() {
    for it in [999, 1_000_001] {
        assert_eq!(encrypt("x", &key("mR3m"), it).unwrap_err(), EncryptError::Iterations);
    }
}
```

- [ ] **Step 2: Run** `CARGO test -p fernjo-import crypto`. Expected: compile FAIL (`encrypt` missing).
- [ ] **Step 3: Implement** `encrypt` with the layout `decrypt` reads; share the key derivation between both. Salt and nonce from `getrandom::fill`, derived key in `Zeroizing`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(import): encrypt values the mRemoteNG way`.

---

### Task 3: Mapping the tree to an export plan

**Files:**
- Create: `crates/fernjo-import/src/mremoteng/export.rs`
- Modify: `mremoteng/mod.rs` (`pub mod export;`), `map.rs` (`display`, `path` become `pub(super)`), `limits.rs` if a helper fits there
- Test: `crates/fernjo-import/tests/export_plan.rs`

**Interfaces:**
- Consumes: `fernjo_core::{Tree, Node, resolve, is_valid_domain}`, `file::{Inherit, MAX_*}`, `report::{Report, Counts, ReportLine, cap}`.
- Produces:

```rust
pub const EXPORT_ITERATIONS: u32 = 10_000;
pub const DEFAULT_KEY_ITERATIONS: u32 = 1000;
pub const MIN_MASTER_PASSWORD_CHARS: usize = 12;
pub const MAX_EXPORT_PASSWORDS: usize = (MAX_PBKDF2_ITERATIONS / EXPORT_ITERATIONS as u64) as usize - 1; // 1999
pub const MAX_EXPORT_DEPTH: usize = MAX_DEPTH; // 59

pub enum CredentialSecret { Password(SecretString), PrivateKey }
pub struct ExportCredential { pub username: Option<String>, pub domain: Option<String>, pub secret: CredentialSecret }
pub type ExportCredentials = HashMap<CredentialId, ExportCredential>;

#[derive(Debug)]
pub struct ExportNode {
    pub id: NodeId,
    pub is_folder: bool,
    pub protocol: Protocol,
    pub name: String,
    pub description: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub domain: String,
    pub resolution: String,        // "FitToWindow" or "ResWxH"
    pub colors: &'static str,      // "Colors16Bit" | "Colors24Bit" | "Colors32Bit"
    pub password: Option<SecretString>,
    pub inherit: Inherit,
    pub children: Vec<ExportNode>,
}
#[derive(Debug)]
pub struct ExportPlan { pub nodes: Vec<ExportNode>, pub report: Report, pub passwords: usize }

pub enum ExportError { NoSuchFolder, TooDeep, TooManyPasswords(usize), TooLarge,
    MasterPasswordTooShort, MasterPasswordMissing, Encryption }
impl ExportError { pub fn code(&self) -> &'static str }
// export_no_such_folder, export_too_deep, export_too_many_passwords, export_too_large,
// master_password_too_short, export_master_password_missing, export_failed

pub fn referenced_credentials(tree: &Tree, folder: Option<NodeId>) -> Result<Vec<CredentialId>, ExportError>;
pub fn plan(tree: &Tree, folder: Option<NodeId>, credentials: Option<&ExportCredentials>) -> Result<ExportPlan, ExportError>;
pub fn check_master(password: &SecretString) -> Result<(), ExportError>;
```

**Rules the signatures do not determine**

- *Scope.* `folder` must be a folder, else `NoSuchFolder`. It becomes the only top node; every field it inherits from above (username, port, domain, resolution, colour depth, credential, keepalive, clipboard) is treated as set on it. `referenced_credentials` returns that node's effective credential plus every credential set on a node in scope, without duplicates.
- *Values* come from `resolve(ancestors, node)`; strings are trimmed, blank means unset. `credentials = None` means "without passwords".
  - username: effective tree value, else the effective credential's username; a `PrivateKey` entry supplies it only to folders and SSH connections.
  - domain: the effective **password** entry's domain if `is_valid_domain`, else the effective tree value.
  - port: effective, for a folder without one the placeholder below.
  - resolution: effective or Fit. Sizes with a name in the spec's list become `ResWxH`; other fixed sizes `FitToWindow`. Colour depth: effective or 32.
  - password: only on a node that sets a credential itself and whose entry is a non-empty password.
- *Folder protocol and port.* "SSH only" means at least one connection and all of them SSH. Folder without an effective port: look at the connections below that have no port set anywhere; SSH only → (`Ssh`, 22), else (`Rdp`, 3389). Folder with a port: that port, protocol `Ssh` if all connections below are SSH only, else `Rdp`. Compute bottom-up in one pass.
- *Inherit.* username, domain, port, resolution, colors: true exactly when the node's own setting (after the scope overlay) is `None` and its written value equals the parent's written value. For top nodes the parent is: username `""`, domain `""`, the node's own default port, `FitToWindow`, `Colors32Bit`. `inherit.password` = the node sets no credential.
- *Text.* Name, host, username, domain: remove what `limits::clean(_, _, false)` removes plus U+FFFE and U+FFFF; description likewise but keep `\n`, `\r`, `\t`. Never cut.
- *Depth and count.* A node below level 59 (top node = 1) → `TooDeep`; more than 1999 written passwords → `TooManyPasswords(n)`. Both messages end in "export a folder instead".
- *Report.* `counts`: folders, ssh, rdp, `credentials` = passwords written, `partial`, `problems`; `skipped` empty. Both lists capped with `cap`, aggregate line first. Exact texts:

| List | When | Text |
|---|---|---|
| partial, aggregate | without passwords, n > 0 nodes in scope set a credential | `{n} credential reference{s} left out (exported without passwords)` |
| partial | without passwords, connection with an effective credential | `its credential is not in the file; a username or domain stored only there is missing` |
| partial | node sets keepalive / clipboard | `its keepalive setting has no equivalent in mRemoteNG and is not carried over` (same with `clipboard`) |
| partial | node sets an unnamed fixed size | `its resolution {w}x{h} has no equivalent in mRemoteNG; written as fit to window` |
| partial | setter of a key entry (with passwords) | `uses a private key, which mRemoteNG has no place for; it has no password in the file` |
| partial | setter of a missing entry (with passwords) | `its stored credential no longer exists; it has no password in the file` |
| partial | setter of an empty password | `its stored password is empty; it has no password in the file` |
| problems | username or domain `""`, not inherited, parent's written value non-empty; or a setter without a written password below a node with one | `has no {username\|domain\|password} here but its folder has one; fernjo would take the folder's value when importing it` |
| problems | characters removed | `characters that cannot be written were removed from its {field}` |
| problems | longer than the reader's `MAX_NAME/HOST/IDENTITY/DESCRIPTION_CHARS`, or `4 * (48 + password_bytes).div_ceil(3) > MAX_PASSWORD_CHARS` | `its {field} is longer than fernjo reads; fernjo would shorten or drop it when importing` |

- [ ] **Step 1: Failing tests** in `tests/export_plan.rs`. Local helpers `folder(name, Settings, children)`, `ssh(name, Settings)`, `rdp(name, Settings)`, `password_entry(user, domain, pw)`, `key_entry(user)`. Tests, each with these assertions:
  - `without_passwords_values_come_from_the_tree_only`: node with a credential, `None` → username `""`, password `None`, aggregate line is `partial[0]`.
  - `a_password_entry_supplies_username_domain_and_password`: tree username beats the entry's; the entry's domain beats the tree's.
  - `a_private_key_entry_supplies_its_username_to_ssh_and_folders_only`: folder and SSH child get `deploy`, RDP child `""`; no domain; `passwords == 0`.
  - `inherit_flags_follow_equality_with_the_parent`: folder user `admin`, child unset → `inherit.username`, value `admin`; child user `dba` → not inherited.
  - `an_unset_top_node_inherits_with_its_default_values`: SSH 22, RDP 3389, all five flags true.
  - `a_folder_without_a_port_takes_the_shared_default_below_it`: SSH only → `(Ssh, 22)`, child port inherited; mixed → `(Rdp, 3389)`, SSH child port 22 not inherited; empty → `(Rdp, 3389)`; port 2222 over SSH → `(Ssh, 2222)`.
  - `an_unnamed_fixed_resolution_is_written_as_fit_and_reported_on_its_setter`: `1000x700` on a folder → one line, path of the folder; child inherits `FitToWindow`.
  - `a_chosen_folder_gets_what_it_inherited_from_above`: username and credential set outside → set and not inherited on the top node, `referenced_credentials` lists the outer id; an unknown id and a connection id → `NoSuchFolder`.
  - `an_empty_value_under_a_parent_value_is_reported`: folder credential with domain `CORP`, RDP child with own credential without domain → one `problems` line containing `no domain here`.
  - `keepalive_and_clipboard_settings_are_reported`.
  - `level_59_is_accepted_and_60_is_refused` (code `export_too_deep`).
  - `1999_passwords_are_accepted_and_2000_refused`: also `assert_eq!(MAX_EXPORT_PASSWORDS, 1999)`.
  - `unwritable_characters_are_removed_and_reported`: `\u{1}`, `\u{202E}`, `\u{FFFE}` gone; description keeps `\r\n\t`.
  - `neither_debug_nor_report_contains_a_password`: sentinel absent from `format!("{plan:?}")` and the serialised report.
- [ ] **Step 2: Run** `CARGO test -p fernjo-import --test export_plan`. Expected: compile FAIL.
- [ ] **Step 3: Implement** `export.rs` to the interface and rules above.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(import): map the tree to a mRemoteNG export plan`.

---

### Task 4: The writer and the round trip

**Files:**
- Create: `crates/fernjo-import/src/mremoteng/write.rs`
- Modify: `mremoteng/mod.rs` (`pub mod write;`)
- Test: `crates/fernjo-import/tests/export_write.rs`, `tests/export_roundtrip.rs`; shared builders in `tests/export_support/mod.rs` (move Task 3's helpers there)

**Interfaces:**
- Consumes: `ExportPlan`, `check_master`, `crypto::{encrypt, DEFAULT_KEY, PROTECTED_PLAINTEXT}`, `file::MAX_FILE_BYTES`.
- Produces: `pub fn write(plan: &ExportPlan, master: Option<&SecretString>) -> Result<Vec<u8>, ExportError>`

**Rules**
- `master = None` and `plan.passwords > 0` → `MasterPasswordMissing`; `Some` is checked with `check_master`.
- Output: `<?xml version="1.0" encoding="utf-8"?>`, newline, `<mrng:Connections …>` with the attributes in the order of `tests/fixtures/owner-confCons.xml`; nodes are `<Node …>`, folders with children nested.
- Node attributes: the full list of that fixture in its order, in a `const` table with the fixture's first connection's values as defaults; all `Inherit*` `false` except the six mapped; folders add `Expanded="false"` where the fixture's folders have it; `Id` is the node id, `PuttySession` `Default Settings`, `Type` `Container`/`Connection`, `Protocol` `SSH2`/`RDP`.
- Escaping (one private function, used for every value): `&amp; &lt; &gt; &quot; &apos; &#x9; &#xA; &#xD;`; any other character XML 1.0 forbids is dropped.
- A node without a password gets `Password=""`. Stop with `TooLarge` as soon as the buffer exceeds `MAX_FILE_BYTES` (checked per node).

- [ ] **Step 1: Failing writer tests** (`export_write.rs`):
  - `attribute_names_and_order_match_a_file_mremoteng_wrote`: parse the fixture and an export with `roxmltree`; the attribute name lists of the root, a folder and a connection are equal.
  - `without_a_master_password_the_file_opens_with_the_default_key`: `KdfIterations="1000"`, `read(&bytes, None)` is `Ok`.
  - `with_a_master_password_the_file_needs_it`: `KdfIterations="10000"`; `read(None)` → `KeyNeeded`, wrong key → `WrongKey`, right key → `Ok`.
  - `passwords_are_never_written_under_the_default_key` → `export_master_password_missing`.
  - `a_master_password_needs_12_characters`: 11 refused, `"ü".repeat(12)` accepted.
  - `hostile_text_stays_well_formed`: name `a<b>&"'`, description `x\r\n\ty]]>`, a username with markup, 100 000-character name: strict `roxmltree` parse gives the exact strings back, `read` succeeds.
  - `a_file_over_32_mib_is_refused`: 8000 connections with 4096-character descriptions → `export_too_large`.
- [ ] **Step 2: Failing round-trip tests** (`export_roundtrip.rs`). Helper `effective(top: &[Node], creds)` returns, in tree order, per node: path of names, folder or connection, description, and for connections host, protocol, effective port, username (tree value else credential's), password, and for RDP only domain (password entry's else tree), resolution and depth. Entries of the re-import come from `ImportPlan.entries`; the imported nodes are the children of `ImportPlan.folder`.
  - `nested_inheritance_round_trips_without_passwords` and `…_with_passwords`: three folder levels, settings set at each level, SSH and RDP, local overrides.
  - `a_chosen_folder_round_trips`: equals the effective values it had inside the full tree.
  - `level_59_round_trips`.
  - `passwords_at_the_limit_import_again`: 1999 passwords, `read` succeeds.
  - `non_ascii_names_passwords_and_master_survive` (umlauts, CJK, emoji).
  - `an_empty_tree_and_an_empty_folder_import_as_empty`.
  - `unset_stays_unset_where_the_format_can_say_it`: SSH-only folders with nothing set → all imported `Settings` are default.
  - `only_the_named_cases_differ`: key credential below a password folder, and an RDP child with a domain-less credential below a `CORP` folder: exactly those nodes differ, each has its `problems` line.
- [ ] **Step 3: Run** `CARGO test -p fernjo-import --test export_write --test export_roundtrip`. Expected: compile FAIL.
- [ ] **Step 4: Implement** `write.rs`.
- [ ] **Step 5: Run** `CARGO test -p fernjo-import`. Expected: PASS. A round-trip difference outside the named cases is a bug in Task 1 or 3: fix it there, with a unit test.
- [ ] **Step 6: Commit** `feat(import): write mRemoteNG connection files`.

---

### Task 5: The `export_mremoteng` command

**Files:**
- Modify: `src-tauri/src/import_commands.rs`, `src-tauri/src/lib.rs` (`generate_handler!`), `src-tauri/src/vault_commands.rs` (guard test)
- Test: the test modules of the first and last file

**Interfaces:**
- Consumes: Task 3 and 4; `require_unlocked_vault`, `ensure_export_target_allowed`, `save_blocking`, `with_store`.
- Produces:

```rust
#[derive(Debug, Serialize)] #[serde(rename_all = "camelCase")]
pub struct MremotengExport { pub file_name: String, pub report: Report }
pub fn export_mremoteng_precheck(state: &AppState, folder: Option<NodeId>, password: Option<&SecretString>) -> Result<(), CommandError>;
pub fn export_mremoteng_to(state: &AppState, path: &Path, folder: Option<NodeId>, password: Option<&SecretString>) -> Result<MremotengExport, CommandError>;
// handlers:
pub async fn export_mremoteng(app: AppHandle, folder_id: Option<NodeId>, password: Option<String>) -> Result<Option<MremotengExport>, CommandError>
```

**Rules**
- Both plain functions share one builder: with a password, `check_master`, `require_unlocked_vault(state, "Exporting with passwords")`, then under vault and store lock clone the tree and copy only the entries of `referenced_credentials` (`vault.get`; `vault.reveal` only for password entries, so no private key is read; a missing id is simply absent). Drop both locks, then `export::plan`. Without a password the vault is not locked or asked.
- `_to`: `ensure_export_target_allowed`, builder, `write`, then `fernjo_fs::write_atomic` with `Parent::CreateDefault`, no backup, `FileMode::OwnerOnly` with a password, else `Default`. Write failure → `save_failed`.
- The handler wraps the password in `SecretString` first, then works like `export_backup` (blocking thread: precheck, save dialog, write).
- `filter_of(Mremoteng)` stays; `export_file_name(Mremoteng, d)` → `fernjo-mremoteng-{d}.xml`.

- [ ] **Step 1: Failing tests** in `import_commands.rs`:
  - `mremoteng_export_without_passwords_works_with_a_locked_vault`.
  - `mremoteng_export_with_passwords_needs_an_unlocked_vault`: no vault and locked → `vault_needed`, no file.
  - `mremoteng_export_with_passwords_imports_with_the_master`: inspect and apply the file in a second state; passwords equal.
  - `a_vault_locked_after_the_precheck_writes_nothing`.
  - `a_folder_deleted_after_the_precheck_writes_nothing` → `export_no_such_folder`.
  - `a_refused_mremoteng_export_leaves_an_existing_file_untouched`: short master onto a file holding `keep me`.
  - `mremoteng_export_into_the_data_folder_is_refused` → `export_target_not_allowed`.
  - `#[cfg(unix)] a_password_export_is_owner_only`: mode `0o600`.
  - extend `dialog_filters_and_default_names_follow_the_kind` with `fernjo-mremoteng-2026-01-02.xml`.
- [ ] **Step 2: Run** `CARGO test -p fernjo-app mremoteng`. Expected: compile FAIL.
- [ ] **Step 3: Implement** functions, `From<ExportError> for CommandError`, handler, registration.
- [ ] **Step 4: Extend the guards** in `vault_commands.rs`: `APP_HANDLE_EXEMPT` gets `("export_mremoteng", "native dialog needs an AppHandle; returns only the file name and report")` (size 10); `NOT_A_COMMAND` gets `"export_mremoteng_to"` (size 5); `table()` gets that entry, run with and without `Some(&sec(EXPORT_PW))` into a temp folder; `no_response_contains_a_secret` also asserts that the written file contains no sentinel.
- [ ] **Step 5: Run** `CARGO test -p fernjo-app`. Expected: PASS, including `command_table_covers_every_tauri_command` and `no_response_contains_a_secret`.
- [ ] **Step 6: Commit** `feat(app): export command for mRemoteNG`.

---

### Task 6: Dialog

**Files:**
- Modify: `ui/src/lib/types.ts`, `api.ts`, `testing.ts`, `import.svelte.ts`, `rows.ts`, `components/ImportDialog.svelte`, `components/ImportReport.svelte`
- Test: `ui/src/lib/import.test.ts`, `rows.test.ts`, `components/ImportDialog.test.ts`

**Interfaces:**
- Consumes: command `export_mremoteng` with `{ folderId, password }`.
- Produces: `interface MremotengExport { fileName: string; report: Report }`; `Api.exportMremoteng(folderId: string | null, password: string | null): Promise<MremotengExport | null>`; `ImportStore.mremotengResult` and `ImportStore.exportMremoteng(folderId, password)`; `folderPaths(children: TreeNode[]): { id: string; path: string }[]` (pre-order, names joined with ` / `); `ImportReport` prop `credentialWords?: [string, string]`, default `["credential", "credentials"]`.

**Dialog:** button "Export for mRemoteNG…" in the Export section toggles a form (like "Full backup…"): select "Export" with "All connections" (value `""`) and the folders; checkbox "Include passwords" (off); when on, `PasswordField`s `mremoteng-password` ("Master password") and `mremoteng-repeat` ("Repeat master password") and the note "At least 12 characters. A file with passwords is only as safe as its master password."; always the note "Names, hosts and user names are readable in the file."; submit "Save file…", `aria-disabled` while busy or while passwords are on and shorter than 12 code points or unequal. `master_password_too_short` shows under the field like the backup error. Passwords are emptied before the call and on close; the form closes on success. Done view: "Saved {fileName}" and `ImportReport` with `["password", "passwords"]`.

- [ ] **Step 1: Failing tests.**
  - `import.test.ts`: `export_mremoteng_passes_scope_and_password_once` (calls `[["f1", "pw-123456789"]]`, step `done`, store holds no password); `null` → `idle`; a thrown error → `error`; ignored while an import is pending.
  - `rows.test.ts`: `folder_paths_lists_folders_in_order` (nested names joined, connections absent).
  - `ImportDialog.test.ts`: rename the action test to six actions; `mremoteng_export_of_everything_sends_no_password` (`[[null, null]]`); `the_chosen_folder_is_sent_by_id` (two folders with the same name keep distinct values); `passwords_need_12_matching_characters` (both inputs have `autocomplete="new-password"`); `mremoteng_passwords_are_cleared_after_the_call_and_on_close`; `the_export_report_counts_passwords`.
- [ ] **Step 2: Run** `pnpm test`. Expected: FAIL.
- [ ] **Step 3: Implement.** `#export` in the store takes a callback that stores the result, so the three exports share it.
- [ ] **Step 4: Run** `pnpm test` and `pnpm lint`. Expected: PASS (includes `secret-inputs.test.ts`, `tokens.test.ts`, the Tauri import guard).
- [ ] **Step 5: Look at it** in the dialog in light and dark (the CLAUDE.md DevTools recipe if the WebView2 runtime is present, otherwise a Chromium harness with the mocked API; the evidence says which).
- [ ] **Step 6: Commit** `feat(ui): export for mRemoteNG in the import and export dialog`.

---

### Task 7: Independent check

**Files:**
- Create: `crates/fernjo-import/examples/mremoteng_export_sample.rs`
- Modify: `tools/mremoteng-vectors.cs`

**Interfaces:**
- Consumes: `export::plan`, `write::write`.
- Produces: `… --example mremoteng_export_sample -- <dir>` writes `<dir>/sample.xml` and `<dir>/sample.expected.json` `{ "password": "...", "iterations": 10000, "nodes": [{ "path": "Servers / web1", "password": "..." | null }] }` from synthetic data (markup and non-ASCII included). `dotnet run tools/mremoteng-vectors.cs -- check <sample.xml> <expected.json>` prints `OK: N nodes, M passwords` and exits 0; any mismatch prints the node path (never a password) and exits 1.

- [ ] **Step 1: Write the check mode**: first argument `check` selects it; the generator behaviour stays as it is. It parses with `XDocument`, requires the root attributes the spec lists plus `ConfVersion="2.6"`, `Type` on every node and `Expanded` on containers, decrypts `Protected` to the marker with BouncyCastle, and decrypts and compares every `Password`.
- [ ] **Step 2: Write the example.**
- [ ] **Step 3: Run** `CARGO run -p fernjo-import --example mremoteng_export_sample -- /src/.m15-sample`, then `dotnet run tools/mremoteng-vectors.cs -- check .m15-sample/sample.xml .m15-sample/sample.expected.json`. Expected: `OK: …`, exit 0. Record both commands and the output line.
- [ ] **Step 4: Prove it can fail**: change one expected password in the JSON, run the check again (exit 1), then delete `.m15-sample`.
- [ ] **Step 5: Run** `git status` — no fixture and no sample file changed. **Commit** `test(import): independent .NET check of a mRemoteNG export`.

---

### Task 8: Documents, gates, pull request

**Files:**
- Create: `Docs/mremoteng-export.md`
- Modify: `Docs/DECISIONS.md`, `CLAUDE.md` ("Project-specific"), `CHANGELOG.md`, `README.md`, `Docs/roadmap.json`, `Docs/ROADMAP.md`

- [ ] **Step 1: Write the documents.** `mremoteng-export.md`: mapping table, inheritance rule, protection, limits, what fernjo cannot read back. DECISIONS: "M15 mRemoteNG export" with the spec's choices and reasons. CLAUDE.md: one bullet (modules, command, the two importer changes, the guard entries, the check commands). CHANGELOG `[Unreleased]`, user-readable: export to mRemoteNG (folder, optional passwords); imports now keep domains and folder display settings that are inherited. README: next to the import description.
- [ ] **Step 2: Run all gates** and record each result: `CARGO fmt --all --check`; `CARGO clippy --workspace --all-targets -- -D warnings`; `CARGO test --workspace`; `pnpm test`; `pnpm lint`; `CARGO deny check` (if the image lacks it, the CI job is the evidence); `bash tools/test-release-scripts.sh`; `dotnet run tools/roadmap.cs -- check`.
- [ ] **Step 3: Final review** of the whole branch (as the chosen execution skill says), fix findings.
- [ ] **Step 4: Roadmap**: tick finished tasks and acceptance criteria with evidence (test names, commands). Add the owner's manual check to the block "Open manual checks (owner)" with its steps: export the real tree with passwords, open it in mRemoteNG 1.76 (File → Open Connections), enter the master password, compare tree, connect one SSH and one RDP entry with a saved password, include one non-ASCII password and master password; export without passwords and see no prompt. The milestone stays `in-progress` until that criterion is ticked or the owner waives it.
- [ ] **Step 5: Commit** (`docs: M15 mRemoteNG export`), push, open the PR to `dev`, wait for green CI (macOS and Windows jobs included), merge as CLAUDE.md allows.
