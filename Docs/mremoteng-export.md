# mRemoteNG export

fernjo writes the connection tree, or one folder of it, as an mRemoteNG `confCons.xml` (`ConfVersion` 2.6) for mRemoteNG 1.76. Code: `crates/fernjo-import/src/mremoteng/` (`export.rs` maps the tree to a plan and the report, `write.rs` encrypts and writes the XML, `crypto.rs` encrypts single values) and `export_mremoteng_to` in `src-tauri/src/import_commands.rs`. Design: [superpowers/specs/2026-11-28-m15-mremoteng-export-design.md](superpowers/specs/2026-11-28-m15-mremoteng-export-design.md). Reasons: [DECISIONS.md](DECISIONS.md), "M15 mRemoteNG export". Whether the real mRemoteNG opens such a file is an owner check (roadmap, "Open manual checks (owner)").

## What is exported

The whole tree, or one folder. A chosen folder becomes the only top node; the user name, domain, port, resolution, colour depth and credential it inherits from above count as set on the folder itself (keepalive and clipboard too, for the report). An inherited credential counts only when a connection in the folder is in effect using it; otherwise neither its password nor the user name and domain stored on it are written. An inherited private-key credential gives its user name only when an SSH connection in the folder takes it. Nothing else from outside the folder is written. An id that is not a folder is refused.

Not exported: private keys, vault entry names and notes, quick connect targets, known hosts and certificate pins. mRemoteNG has no attribute for the clipboard switch or the SSH keepalive.

## File

UTF-8 XML. Root `mrng:Connections` (`xmlns:mrng="http://mremoteng.org"`) with `Name="Connections"`, `Export="false"`, `EncryptionEngine="AES"`, `BlockCipherMode="GCM"`, `KdfIterations`, `FullFileEncryption="false"`, `Protected` and `ConfVersion="2.6"`.

Every `Node` carries the full attribute set of a file mRemoteNG itself wrote (`tests/fixtures/owner-confCons.xml` in `fernjo-import`), in its order (`NODE_ATTRIBUTES` in `write.rs`). Attributes fernjo has no setting for hold fixed defaults: redirections off, gateway and VNC fields empty or default. Tree order is kept.

Names, descriptions, hosts, user names and domains are readable in the file. Only the passwords are encrypted, one by one.

## Mapping

| Attribute | Value |
|---|---|
| `Name` | node name, trimmed |
| `Type` | `Container` (folder) or `Connection` |
| `Expanded` | `false`, folders only |
| `Descr` | description; line breaks and tabs are kept |
| `Id` | fernjo node id |
| `Hostname` | host, trimmed; empty on folders |
| `Protocol` | `SSH2` or `RDP` (folders: see below) |
| `PuttySession` | `Default Settings` |
| `Username` | effective tree setting; else, with passwords, the user name of the effective credential (a blank value counts as unset) |
| `Domain` | with passwords, the domain of the effective password credential if it is a valid domain; else the effective tree setting |
| `Port` | effective setting, else 22 (SSH) or 3389 (RDP) |
| `Resolution` | `FitToWindow`, or `ResWxH` for a fixed size mRemoteNG has a name for (`NAMED_SIZES` in `export.rs`); any other fixed size is written as `FitToWindow` |
| `Colors` | `Colors16Bit`, `Colors24Bit` or `Colors32Bit` (also the default) |
| `Password` | only with passwords, and only on a node that sets a credential itself |

"Effective" means what fernjo would use when connecting: the node's own setting, then the folders upward, then the default. The same rules apply to folders and to both protocols; fernjo ignores the domain for SSH. One exception: a private-key credential never supplies a domain, and supplies its user name only to SSH connections and folders, because fernjo does not read a key entry for RDP.

A **folder** also has a protocol and a port. With a port set on it or above, it carries that port, and `SSH2` if all connections below are SSH, otherwise `RDP`. Without one, only the connections below that have no port set on the way down count: `SSH2` and 22 if there are such connections and all are SSH, otherwise `RDP` and 3389.

## Inheritance

`InheritUsername`, `InheritDomain`, `InheritPort`, `InheritResolution` and `InheritColors` are `true` exactly when the node sets nothing itself for that field and the written value equals the parent's written value. Above the top level the parent counts as unset (empty user name and domain; the node's own default port, resolution and colour depth), which covers the direct children of the root, where mRemoteNG ignores the flags. The attribute holds the node's value also when the flag is on.

`InheritPassword` is `true` exactly when the node sets no credential itself. All other `Inherit*` flags are `false`. `Name` and `Hostname` are never inherited.

## Passwords and protection

| | Without passwords (default) | With passwords |
|---|---|---|
| Key | mRemoteNG's default `mR3m` | the master password, as typed (no trimming, no Unicode normalisation) |
| `KdfIterations` | 1000 | 10000 |
| Vault | not read; may be locked, missing or unusable | must exist and be unlocked |
| File mode on Unix | default | owner only (0600) |

Each encrypted value is `base64(salt[16] || nonce[16] || ciphertext || tag[16])`: AES-256-GCM with the salt as associated data, key = PBKDF2-HMAC-SHA1 over the password with one byte per character (as mRemoteNG takes it; the encrypted text itself is UTF-8) with `KdfIterations`, fresh salt and nonce per value.

`Protected` is a word encrypted that way: `ThisIsNotProtected` under `mR3m`, `ThisIsProtected` under a master password, as mRemoteNG 1.76 saves them. mRemoteNG opens the file without a prompt only when `mR3m` decrypts it to `ThisIsNotProtected`; otherwise it asks for the password. fernjo's importer takes either word as proof that the key is right and refuses anything else.

The master password needs at least 12 characters, counted as Unicode characters, and every one of them must be in the range U+0000 to U+00FF (ASCII and letters such as ä, é or ß): mRemoteNG cannot use any other character, such as € (`master_password_unsupported_character`). Rust checks both and nothing stores it. **A file with passwords is only as safe as its master password**: anyone who has the file can guess offline, and 10000 PBKDF2-SHA1 rounds slow that down little. Use a long one and delete the file when it has served its purpose.

A private-key credential, a credential that no longer exists and an empty stored password give an empty `Password` and a report line. A private key is never read.

The target may not lie in fernjo's data, settings or device folder, or in a data folder chosen for the next start (`export_target_not_allowed`). The file is written atomically, without a `.bak`.

## Limits

fernjo only writes a file it can read again. Each refusal names the limit, ends in "export a folder instead" and writes nothing.

| Limit | Value | Error code |
|---|---|---|
| Nesting of folders and connections in the file | 59 levels, counted from the top of the export (fernjo trees allow 60) | `export_too_deep` |
| Nodes with a password | 1999 (the reader's 20 000 000 iteration budget at 10000 rounds, one key check included) | `export_too_many_passwords` |
| File size | 32 MiB; a node takes a few KB, so roughly 10 000 nodes | `export_too_large` |

Depth and password count are checked before the save dialog opens. So is the least the file can take: the plan counts for every folder and connection the bytes its fixed attributes need at least (`MIN_NODE_BYTES` in `write.rs`, derived from the attribute table) plus its text, and stops there with `export_too_large`, so a tree that cannot fit (roughly 12 000 nodes, or fewer with long text) is never planned in full. The exact size is known only once the file is built: a file that is only just too large, or too large because of escaped characters or encrypted passwords, is refused after the dialog.

Other refusals: `master_password_too_short`, `master_password_unsupported_character`, `vault_needed`, `vault_unusable`, `export_no_such_folder`, `export_target_not_allowed`, `save_failed`.

A value longer than the reader accepts is written in full (mRemoteNG has no such limit) and reported: name, host and user name or domain above 256 characters, description above 4096, a password above 12240 bytes.

## Text safety

Every value goes through one escaping function (`escape` in `write.rs`): markup characters and quotes become entities, tab and line breaks become character references. Control characters, the layout controls the importer also removes (direction marks and the like) and U+FFFE and U+FFFF are left out of every value except passwords (descriptions keep line breaks and tabs), and the node is reported.

## Report

The dialog shows the name of the saved file and a report, capped like the import report (the plan keeps no more lines than that and counts the rest). It holds names, paths and numbers, never a secret:

- counts of folders, SSH and RDP connections and passwords written;
- without passwords: how many credential references were left out, and each connection that has a credential in effect (a user name or domain stored only there is missing from the file);
- private keys, dangling references, empty stored passwords;
- keepalive and clipboard settings, on each node that sets one;
- resolutions without an equivalent, on the node that sets one;
- removed characters and over-long values;
- nodes fernjo would read back differently (below).

## What fernjo reads back differently

Importing the file (see [DECISIONS.md](DECISIONS.md), "M5 mRemoteNG format facts and mapping" and "M15 mRemoteNG export") gives the same tree shape, order, names, descriptions, hosts and protocols, and per connection the same effective port, user name, password and, for RDP, domain, resolution and colour depth, except:

- **Without passwords** (the default export): the file holds no password, so the import creates no credential. A user name or domain stored only on a credential is missing too, and where a credential's domain would win over the tree's, only the tree's domain (or none) comes back. The report names each connection that has a credential in effect.
- **Empty here, set above.** mRemoteNG can express "empty, not inherited"; fernjo treats a blank value as unset. A node whose written user name or domain is empty, or that has no password because its credential is a private key, dangling or empty, takes the value of a folder above that has one. Every such node gets the line "has no ... here but its folder has one; fernjo would take the folder's value when importing it" (domain: not on SSH connections).
- **Not carried:** keepalive, clipboard, private keys.
- **Removed characters and over-long values** (above): what the file lacks, or what the import cuts or drops, is gone. Each is reported.
- **Unnamed fixed resolutions** come back as fit to window, also on the nodes that inherit them; the line is on the node that sets one.
- **Settings may become explicit.** Where the format cannot say "unset" (for example the port in a folder that holds SSH and RDP connections without one), a default is written and comes back as a setting of its own, with the same effect. A user name or domain taken from a credential comes back as a tree setting.
- The import puts everything below a new folder, creates new node ids and new vault entries (named as every mRemoteNG import names them).

## Checks

- `cargo test -p fernjo-import` (`tests/export_plan.rs`, `export_write.rs`, `export_roundtrip.rs`, and the memory bound of the plan in `tests/memory.rs`).
- `cargo test -p fernjo-app` (the command's tests, the no-secret guard and the command count guard).
- Independent check of a generated file, without fernjo code on the reading side (.NET 10, BouncyCastle; run by hand, never by CI):

```bash
cargo run -p fernjo-import --example mremoteng_export_sample -- <dir>
dotnet run tools/mremoteng-vectors.cs -- check <dir>/sample.xml <dir>/sample.expected.json
```

  It covers a file with passwords: strict XML parsing, the required root and node attributes, `Protected`, node order and every password. It does not compare the other attribute values.
