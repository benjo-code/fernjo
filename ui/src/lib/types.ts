// Shapes of the data that crosses the IPC boundary. They mirror the serde output of
// `fernjo-core` and `src-tauri/src/commands.rs`; TypeScript never derives validity or
// inherited values itself.

export type Protocol = "ssh" | "rdp";

/** A connection typed into the quick connect field; Rust parses it and never stores it. */
export interface QuickTarget {
  protocol: Protocol;
  host: string;
  port: number;
  user: string | null;
}

/** How big an RDP desktop is: it follows the tab, or has a fixed size in pixels. */
export type RdpResolution = { mode: "fit" } | { mode: "fixed"; width: number; height: number };

/** Local settings of a node; a missing key means "inherit". */
export interface Settings {
  username?: string;
  port?: number;
  keepaliveSecs?: number;
  credential?: string;
  domain?: string;
  rdpResolution?: RdpResolution;
  rdpColorDepth?: number;
  rdpClipboard?: boolean;
}

interface NodeBase {
  id: string;
  name: string;
  description: string;
  settings: Settings;
}

export interface FolderNode extends NodeBase {
  type: "folder";
  children: TreeNode[];
}

export interface ConnectionNode extends NodeBase {
  type: "connection";
  protocol: Protocol;
  host: string;
}

export type TreeNode = FolderNode | ConnectionNode;

export type Source =
  { kind: "local" } | { kind: "folder"; id: string; name: string } | { kind: "default" };

export interface FieldInfo<T> {
  local: T | null;
  effective: T | null;
  source: Source;
}

export interface ResolvedNode {
  id: string;
  kind: "folder" | "connection";
  name: string;
  description: string;
  protocol: Protocol | null;
  host: string | null;
  username: FieldInfo<string>;
  port: FieldInfo<number>;
  keepaliveSecs: FieldInfo<number>;
  /** A vault entry id; the name is looked up in the unlocked credential list. */
  credential: FieldInfo<string>;
  domain: FieldInfo<string>;
  rdpResolution: FieldInfo<RdpResolution>;
  rdpColorDepth: FieldInfo<number>;
  rdpClipboard: FieldInfo<boolean>;
}

/** Partial update: a key left out keeps the value, `null` resets to inherit. */
export interface NodePatch {
  name?: string;
  description?: string;
  host?: string;
  protocol?: Protocol;
  username?: string | null;
  port?: number | null;
  keepaliveSecs?: number | null;
  /** A vault entry id sets it; `null` resets to inherit. */
  credential?: string | null;
  domain?: string | null;
  rdpResolution?: RdpResolution | null;
  rdpColorDepth?: number | null;
  rdpClipboard?: boolean | null;
}

export type Notice =
  | { kind: "restoredFromBackup"; badFile: string | null }
  | { kind: "syncConflicts"; files: string[] }
  | { kind: "settingsUnreadable"; message: string }
  | { kind: "deviceFolderInsideDataDir"; path: string };

export interface Snapshot {
  children: TreeNode[];
  notices: Notice[];
}

export interface Mutation {
  id: string | null;
  snapshot: Snapshot;
}

/** Error from a command: a stable `code` and a message fit for display. */
export interface ApiError {
  code: string;
  message: string;
}

/** What the vault commands report. `reason` and `path` are only set where Rust has them. */
export interface VaultStatus {
  state: "none" | "locked" | "unlocked" | "unusable";
  reason: string | null;
  path: string | null;
  /** The key store holds this vault's key. */
  autoUnlock: boolean;
  /**
   * Why the automatic unlock at startup did not work (locked only). Rust never deletes the stored
   * key for any of these, except that `keychain_unavailable` means nothing is known about one.
   */
  autoUnlockIssue: AutoUnlockIssue | null;
}

/** Wire codes of the startup auto-unlock failure; Rust may add more; the UI falls back to a neutral line for an unknown code and shows no line for `keychain_unavailable`. */
export type AutoUnlockIssue =
  "key_not_accepted" | "keychain_unavailable" | "unavailable" | "rolled_back";

/** A credential as the UI sees it: never a secret field. */
export interface CredentialInfo {
  id: string;
  name: string;
  kind: "password" | "privateKey";
  username: string | null;
  domain: string | null;
  notes: string;
}

interface DraftBase {
  name: string;
  username?: string;
  domain?: string;
  notes?: string;
}

/** A new credential. Secret fields that do not belong to the kind are left out entirely. */
export type CredentialDraft =
  | (DraftBase & { kind: "password"; password: string })
  | (DraftBase & { kind: "privateKey"; privateKey: string; passphrase?: string });

/** Partial update: a key left out keeps the value; a present secret field replaces the secret. */
export interface CredentialUpdate {
  name?: string;
  username?: string;
  domain?: string;
  notes?: string;
  password?: string;
  privateKey?: string;
  /** Sets or replaces the passphrase; a new `privateKey` without it keeps the stored one. */
  passphrase?: string;
  /** Removes the stored passphrase (never sent together with `passphrase`). */
  clearPassphrase?: boolean;
}

/** A node that references a credential. */
export interface UsageItem {
  id: string;
  name: string;
  kind: "folder" | "connection";
}

/** The only response that carries secret values (the explicit "reveal" action). */
export interface RevealedSecret {
  password?: string;
  privateKey?: string;
  passphrase?: string;
}

export interface DataFolderInfo {
  /** The folder in use; while a restart is pending, the folder chosen for the next start. */
  path: string;
  source: "env" | "settings" | "default";
  changeable: boolean;
  restartRequired: boolean;
  /** Data files that were already in the chosen folder and were kept. */
  existingFiles: string[];
}

/** The Tauri commands as a typed interface (replaced by a mock in tests). */
export interface Api {
  listTree(): Promise<Snapshot>;
  /** Re-reads connections.json after it changed on disk and returns the adopted tree. */
  reloadTree(): Promise<Snapshot>;
  getNode(id: string): Promise<ResolvedNode>;
  createFolder(parentId: string | null, index: number | null, name: string): Promise<Mutation>;
  createConnection(
    parentId: string | null,
    index: number | null,
    name: string,
    protocol: Protocol,
    host: string,
  ): Promise<Mutation>;
  updateNode(id: string, patch: NodePatch): Promise<Mutation>;
  moveNode(id: string, parentId: string | null, index: number): Promise<Mutation>;
  /** Moves several nodes in one atomic step; `index` counts the new parent's children after all were taken out. */
  moveNodes(ids: string[], parentId: string | null, index: number): Promise<Mutation>;
  duplicateNode(id: string): Promise<Mutation>;
  deleteNode(id: string): Promise<Mutation>;
  vaultStatus(): Promise<VaultStatus>;
  vaultCreate(password: string, remember: boolean): Promise<VaultStatus>;
  vaultUnlock(password: string, remember: boolean): Promise<VaultStatus>;
  /** Unlocks a vault file that is older than the last version this device opened. */
  vaultUnlockOlder(password: string, remember: boolean): Promise<VaultStatus>;
  vaultLock(): Promise<VaultStatus>;
  vaultChangePassword(old: string, next: string): Promise<VaultStatus>;
  vaultSetAutoUnlock(enabled: boolean): Promise<VaultStatus>;
  listCredentials(): Promise<CredentialInfo[]>;
  getCredential(id: string): Promise<CredentialInfo>;
  createCredential(draft: CredentialDraft): Promise<CredentialInfo>;
  updateCredential(id: string, update: CredentialUpdate): Promise<CredentialInfo>;
  credentialUsage(id: string): Promise<UsageItem[]>;
  deleteCredential(id: string): Promise<Mutation>;
  revealCredential(id: string): Promise<RevealedSecret>;
  getDataFolder(): Promise<DataFolderInfo>;
  /** Opens the folder picker; `null` when it was cancelled. */
  chooseDataFolder(): Promise<DataFolderInfo | null>;
  /**
   * Restarts the app like a close: with a connected session Rust asks first ("Restart fernjo?").
   * No sync push runs first: sync is paused while a data folder change waits for the restart.
   * Resolves at once, also when the user keeps the app open.
   */
  restartApp(): Promise<void>;
  /**
   * Starts a session. Terminal output reaches `onEvent` as an `ArrayBuffer`, events as parsed
   * objects. Resolves with the session id.
   */
  openSession(
    nodeId: string,
    onEvent: (e: SessionEvent | ArrayBuffer) => void,
    cols: number,
    rows: number,
  ): Promise<string>;
  /** Parses `[ssh://|rdp://][user@]host[:port]`; rejects with a `quick_*` error. */
  quickParse(input: string): Promise<QuickTarget>;
  /** The OS clipboard text for the terminal menu Paste; rejects with `clipboard_*` errors. */
  clipboardReadText(): Promise<string>;
  /** Like `openSession` for a target that is not in the tree. */
  openQuickSession(
    target: QuickTarget,
    onEvent: (e: SessionEvent | ArrayBuffer) => void,
    cols: number,
    rows: number,
  ): Promise<string>;
  /**
   * Creates the session of a tab that was restored from the last run; it starts disconnected
   * (Rust sends the explaining state event) and connects with `reconnectSession`.
   */
  restoreSession(
    target: TargetView,
    onEvent: (e: SessionEvent | ArrayBuffer) => void,
    cols: number,
    rows: number,
  ): Promise<string>;
  getOpenTabs(): Promise<OpenTabsInfo>;
  setReopenTabs(enabled: boolean): Promise<OpenTabsInfo>;
  /** Saves the open tabs (targets only) and the index of the active one. */
  saveOpenTabs(tabs: SavedTab[], active: number | null): Promise<void>;
  sessionInput(id: string, data: Uint8Array): Promise<void>;
  /** RDP: keyboard and mouse events (at most 256 per call; coordinates are desktop pixels). */
  rdpInput(id: string, events: RdpInputEvent[]): Promise<void>;
  /** RDP: text copied locally, offered to the remote clipboard. */
  rdpClipboard(id: string, text: string): Promise<void>;
  sessionResize(id: string, cols: number, rows: number): Promise<void>;
  sessionAck(id: string, bytes: number): Promise<void>;
  closeSession(id: string): Promise<void>;
  reconnectSession(id: string, cols: number, rows: number): Promise<void>;
  answerPrompt(id: string, promptId: number, answer: PromptAnswer): Promise<void>;
  resumeSession(id: string, skipCredential: boolean): Promise<void>;
  openExternalUrl(url: string): Promise<void>;
  getTerminalSettings(): Promise<TerminalSettings>;
  setTerminalSettings(s: {
    fontFamily: string | null;
    fontSize: number;
    scrollback: number;
    closeOnExit: boolean;
  }): Promise<TerminalSettings>;
  getTheme(): Promise<ThemeInfo>;
  setTheme(theme: Theme): Promise<ThemeInfo>;
  getVaultAutoLock(): Promise<AutoLockInfo>;
  /** `null` turns it off; Rust refuses a value outside 1 to 1440 with `invalid_auto_lock`. */
  setVaultAutoLock(minutes: number | null): Promise<AutoLockInfo>;
  /** The throttled heartbeat of user input; restarts Rust's idle clock. */
  noteActivity(): Promise<void>;
  /** Opens the native file picker; `null` when it was cancelled. */
  importPick(kind: ImportKind): Promise<PickedFile | null>;
  /** The secret is an mRemoteNG key or a backup password; the only secret that goes in. */
  importInspect(secret: string | null): Promise<ImportPreview>;
  importApply(options: { withoutPasswords: boolean }): Promise<ApplyResult>;
  importCancel(): Promise<void>;
  /** Opens the save dialog and writes the file; `null` when it was cancelled. */
  exportConnections(): Promise<ExportInfo | null>;
  exportBackup(password: string): Promise<ExportInfo | null>;
  /**
   * Writes the folder (`null` = everything) as an mRemoteNG file. A password is the file's
   * master password and means "with passwords".
   */
  exportMremoteng(
    folderId: string | null,
    password: string | null,
  ): Promise<MremotengExport | null>;
  syncStatus(): Promise<SyncStatus>;
  /** `caPem` is `null` when the hub's certificate comes from a public CA. */
  syncSetup(
    url: string,
    secret: string,
    caPem: string | null,
    deviceName: string,
  ): Promise<SyncStatus>;
  /** The explicit reveal: the pairing code contains the keys of the sync group. */
  syncPairingCode(): Promise<string>;
  /** Without `confirmReplace` Rust answers `needs_confirmation` with the counts and changes nothing. */
  syncJoin(code: string, deviceName: string, confirmReplace: boolean): Promise<SyncStatus>;
  syncNow(): Promise<SyncStatus>;
  syncReseed(): Promise<SyncStatus>;
  syncEditSecret(secret: string): Promise<SyncStatus>;
  syncLeave(): Promise<SyncStatus>;
  syncDismissFindings(): Promise<void>;
  updateStatus(): Promise<UpdateStatus>;
  /** `manual` is true only for a click on "Check now" or "Retry": it reports failures and ignores a skip. */
  updateCheck(manual: boolean): Promise<UpdateStatus>;
  updateInstall(): Promise<UpdateStatus>;
  updateSkip(): Promise<UpdateStatus>;
  setCheckForUpdates(on: boolean): Promise<UpdateStatus>;
  /** Rust builds the URL from the version on offer; the webview never supplies one. */
  updateOpenReleasePage(): Promise<void>;
  /** Subscribes to the `update-status` event; resolves with the function that unsubscribes. */
  onUpdateStatus(handler: (status: UpdateStatus) => void): Promise<() => void>;
  /** Subscribes to the `sync-status` event; resolves with the function that unsubscribes. */
  onSyncStatus(handler: (status: SyncStatus) => void): Promise<() => void>;
  /** Subscribes to the `vault-status` event (Rust locked the vault); resolves with the unsubscribe function. */
  onVaultStatus(handler: (status: VaultStatus) => void): Promise<() => void>;
  // The file panel of an SSH session (wire contract in `sftp_commands.rs`). The four listing
  // calls can reject with `cancelled` when a newer one overtook them.
  /** Opens the panel's channel and lists the folder shown last, or the home folder. */
  sftpOpen(id: string): Promise<RemoteListing>;
  sftpNavigate(id: string, to: NavTarget): Promise<RemoteListing>;
  /** Answers the shown folder read again; the folder may exist although the call failed. */
  sftpNewFolder(id: string, listing: number, name: string): Promise<RemoteListing>;
  /** Never replaces; the entry may have its new name although the call failed. */
  sftpRename(id: string, listing: number, index: number, name: string): Promise<RemoteListing>;
  /** Starts a job and resolves with its id; the job itself arrives on the session channel. */
  sftpDelete(id: string, listing: number, indices: number[]): Promise<number>;
  /** Asks for the target folder in a native dialog; `null` when it was cancelled. */
  sftpDownload(id: string, listing: number, indices: number[]): Promise<number | null>;
  /** Asks for files or a folder in a native dialog; `null` when it was cancelled. */
  sftpUpload(id: string, listing: number, kind: UploadKind): Promise<number | null>;
  /** Uploads the files of a drop (`onFilesDrop`) into the folder of the listing. */
  sftpUploadDropped(id: string, listing: number, dropId: number): Promise<number>;
  sftpCancel(id: string, job: number): Promise<void>;
  sftpAnswer(id: string, job: number, question: number, answer: OverwriteAnswer): Promise<void>;
  /** Takes the finished jobs off the list and resolves with their ids. */
  sftpClearFinished(id: string): Promise<number[]>;
  /** Subscribes to the `files-drop` event; resolves with the function that unsubscribes. */
  onFilesDrop(handler: (drop: DropNotice) => void): Promise<() => void>;
}

/** An entry of a remote folder. The name is for showing only. */
export interface RemoteEntry {
  name: string;
  kind: "folder" | "file" | "link" | "other";
  /** Bytes; `null` when the server sent none. */
  size: number | null;
  /** Seconds since 1970; `null` when the server sent none. */
  modified: number | null;
}

/** A remote folder as it was read. Entries are addressed by (`listing`, index). */
export interface RemoteListing {
  listing: number;
  path: string;
  /** `"/"`, then one name per level. */
  crumbs: string[];
  entries: RemoteEntry[];
  /** There are more entries than are listed. */
  truncated: boolean;
  /** Entries left out because their names cannot be used. */
  leftOut: number;
}

/** Where the file panel goes. */
export type NavTarget =
  | { to: "entry"; listing: number; index: number }
  | { to: "up" }
  | { to: "crumb"; listing: number; index: number }
  | { to: "refresh" }
  | { to: "path"; text: string };

export type UploadKind = "files" | "folder";

export type JobState = "waiting" | "running" | "done" | "failed" | "cancelled";

/** One transfer or delete of a session, sent whole on every change. */
export interface TransferJob {
  /** Counts up within the tab and is never used twice. */
  id: number;
  op: "download" | "upload" | "delete";
  label: string;
  state: JobState;
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
  /** The name being worked on; empty unless the job runs. */
  current: string;
  /** A sentence, only for `failed`. */
  error: string | null;
  /** Empty until the job is finished. */
  report: string[];
  /** Report lines that were not kept. */
  moreLines: number;
  /** What the running job waits for an answer to. */
  question: { id: number; name: string; linkTarget: boolean } | null;
}

export type OverwriteAnswer = "replace" | "skip" | "replaceAll" | "skipAll" | "cancel";

/** The `files-drop` event: files were dropped on the window at this position (CSS pixels). */
export interface DropNotice {
  id: number;
  count: number;
  x: number;
  y: number;
}

export type UpdateState =
  | "idle"
  | "checking"
  | "upToDate"
  | "available"
  | "downloading"
  | "ready"
  | "installing"
  | "failed";

export type UpdateInstall =
  { kind: "selfUpdate" } | { kind: "releasePage"; reason: "package_install" | "not_writable" };

/** The wire type of `update_status` and the `update-status` event (see `updater.rs`). */
export interface UpdateStatus {
  state: UpdateState;
  currentVersion: string;
  version: string | null;
  /** Release notes: shown as plain text only. */
  notes: string | null;
  install: UpdateInstall | null;
  received: number | null;
  total: number | null;
  /** A fixed code, only in `failed`. */
  error: string | null;
  checkEnabled: boolean;
  skipped: boolean;
  unsavedReason: UnsavedReason | null;
}

export type SyncState =
  "off" | "ok" | "offline" | "waiting_for_unlock" | "rolled_back" | "error" | "needs_confirmation";

export type SyncFindingKind =
  | "conflictCopy"
  | "keptEdit"
  | "placementKept"
  | "moveUndone"
  | "entryConflictCopy"
  | "entryKeptEdit"
  | "passwordChangeDropped";

export interface SyncFinding {
  id: string;
  name: string;
  kind: SyncFindingKind;
  message: string;
}

export interface SyncConfirmation {
  connections: number;
  folders: number;
  /** `null` while the vault is locked. */
  vaultEntries: number | null;
  hasVault: boolean;
}

/** The wire type of `sync_status` and the `sync-status` event (see `sync_commands.rs`). */
export interface SyncStatus {
  state: SyncState;
  /** RFC 3339 UTC of the last successful run since the app started. */
  lastSyncedAt: string | null;
  pendingChanges: number;
  deviceName: string | null;
  hubUrl: string | null;
  findings: SyncFinding[];
  error: ApiError | null;
  running: boolean;
  applied: number;
  confirmation: SyncConfirmation | null;
}

export type ImportKind = "mremoteng" | "connections" | "backup";

export interface PickedFile {
  fileName: string;
}

/** Names and paths only, never a password. */
export interface ReportLine {
  path: string;
  text: string;
}

export interface Counts {
  folders: number;
  ssh: number;
  rdp: number;
  credentials: number;
  sharedCredentials: number;
  skipped: number;
  partial: number;
  problems: number;
}

export interface Report {
  counts: Counts;
  skipped: ReportLine[];
  partial: ReportLine[];
  problems: ReportLine[];
}

export interface BackupSummary {
  createdAt: string;
  app: string;
  folders: number;
  connections: number;
  credentials: number;
}

export interface ImportPreview {
  kind: ImportKind;
  fileName: string;
  /** mRemoteNG and connections imports. */
  report: Report | null;
  /** Restores. */
  backup: BackupSummary | null;
  /** Applying needs an unlocked vault. */
  needsVault: boolean;
  vault: VaultStatus;
}

export interface RestoreSummary {
  createdAt: string;
  folders: number;
  connections: number;
  credentials: number;
}

export interface ApplyResult {
  snapshot: Snapshot;
  report: Report | null;
  restored: RestoreSummary | null;
}

export interface ExportInfo {
  fileName: string;
  /** Credential references left out of a connections export. */
  droppedCredentials: number;
}

export interface MremotengExport {
  fileName: string;
  /** What the format could not carry; `counts.credentials` is the passwords written. */
  report: Report;
}

export type SessionState = "connecting" | "needsVault" | "connected" | "disconnected";

/** What the user is asked. Never contains a secret. */
export type Prompt =
  | { kind: "hostKey"; host: string; port: number; keyType: string; fingerprint: string }
  | {
      kind: "hostKeySynced";
      host: string;
      port: number;
      keyType: string;
      fingerprint: string;
    }
  | {
      kind: "hostKeyChanged";
      host: string;
      port: number;
      keyType: string;
      old: string[];
      new: string;
    }
  | {
      kind: "keyboardInteractive";
      /** The host the connection goes to: the prompt names it as the one asking. */
      host: string;
      name: string;
      instructions: string;
      prompts: { text: string; echo: boolean }[];
    }
  | { kind: "certificate"; host: string; port: number; fingerprint: string }
  | { kind: "certificateChanged"; host: string; port: number; old: string; new: string }
  | { kind: "password"; user: string; host: string }
  | { kind: "username"; host: string }
  | { kind: "keyPassphrase" };

/** A JSON message on a session channel. */
export type SessionEvent =
  | {
      kind: "state";
      state: SessionState;
      detail: string | null;
      /** The shell's exit status when the remote reported one. */
      exitStatus: number | null;
      /** `true` only for an orderly end of a connected session; the tab may then close itself. */
      endedCleanly: boolean;
    }
  | { kind: "prompt"; id: number; prompt: Prompt }
  /** RDP: the remote desktop has this size in pixels (before the first region and on a change). */
  | { kind: "desktop"; width: number; height: number }
  /** RDP: the remote side copied this text. */
  | { kind: "clipboard"; text: string }
  /**
   * RDP: the effective settings of the plan this attempt uses (first event of every attempt). The
   * clipboard marker and the clipboard sync follow `clipboard`; `host` is named in the marker.
   */
  | { kind: "rdpSettings"; clipboard: boolean; host: string }
  /** SSH: a job of the file panel changed. */
  | { kind: "job"; job: TransferJob };

/** One keyboard or mouse event for an RDP session; coordinates are desktop pixels. */
export type RdpInputEvent =
  | { kind: "key"; scancode: number; extended: boolean; pressed: boolean }
  | { kind: "mouseMove"; x: number; y: number }
  | { kind: "mouseButton"; button: "left" | "middle" | "right" | "x1" | "x2"; pressed: boolean }
  | { kind: "wheel"; vertical: boolean; delta: number };

/** The user's answer to a prompt (UI to Rust only). */
export type PromptAnswer =
  | { kind: "hostKey"; decision: "once" | "always" | "reject" }
  | { kind: "hostKeyChanged"; decision: "replace" | "reject" }
  | { kind: "secrets"; values: string[] }
  | { kind: "text"; value: string }
  | { kind: "cancel" };

export type Theme = "system" | "light" | "dark";

/** Why settings only live in memory. */
export type UnsavedReason = "env" | "settingsUnusable" | "noConfigDir";

export interface ThemeInfo {
  theme: Theme;
  /** `false` when the choice only lives in memory. */
  persistent: boolean;
  /** Why it is not saved; `null` when it is. */
  unsavedReason: UnsavedReason | null;
}

/** The vault auto-lock setting (`get_vault_auto_lock`). */
export interface AutoLockInfo {
  /** Idle minutes before the vault locks itself; `null` is off. */
  minutes: number | null;
  persistent: boolean;
  unsavedReason: UnsavedReason | null;
}

export interface TerminalSettings {
  /** `null` means the default monospace stack. */
  fontFamily: string | null;
  fontSize: number;
  scrollback: number;
  /** Close the tab when the shell ends cleanly. */
  closeOnExit: boolean;
  /** `false` when the values only live in memory. */
  persistent: boolean;
  /** Why they are not saved; `null` when they are. */
  unsavedReason: UnsavedReason | null;
}

/** A session target on the wire: exactly one of the two fields is present. */
export interface TargetView {
  node?: string;
  quick?: QuickTarget;
}

/** One tab as it is saved: exactly one of the two fields is present. */
export interface SavedTab {
  node?: string;
  quick?: QuickTarget;
}

/** A saved tab that still resolves; the title, protocol and credential use come from the tree. */
export interface RestorableTab {
  target: TargetView;
  protocol: Protocol;
  title: string;
  /** The connection has an effective credential, so connecting needs the vault. */
  usesVault: boolean;
}

/** `get_open_tabs` / `set_reopen_tabs`. */
export interface OpenTabsInfo {
  /** The "Reopen tabs on start" setting. */
  reopen: boolean;
  /** `false` when the setting only lives in memory. */
  persistent: boolean;
  unsavedReason: UnsavedReason | null;
  /** Index into `tabs` of the tab that was active. */
  active: number | null;
  tabs: RestorableTab[];
}
