// Test helpers shared by the UI unit tests (not shipped: nothing in the app imports this file).
import type {
  Api,
  ApiError,
  ApplyResult,
  AutoLockInfo,
  ConnectionNode,
  CredentialInfo,
  DataFolderInfo,
  FolderNode,
  ImportPreview,
  Mutation,
  Protocol,
  Report,
  ResolvedNode,
  SessionEvent,
  Snapshot,
  SyncStatus,
  UpdateStatus,
  OpenTabsInfo,
  TerminalSettings,
  Theme,
  ThemeInfo,
  TreeNode,
  VaultStatus,
  DropNotice,
  RemoteEntry,
  RemoteListing,
  TransferJob,
} from "./types";
import { SessionStore } from "./sessions.svelte";

export function folder(name: string, children: TreeNode[] = [], extra: Partial<FolderNode> = {}) {
  const node: FolderNode = {
    id: name,
    type: "folder",
    name,
    description: "",
    settings: {},
    children,
    ...extra,
  };
  return node;
}

export function conn(
  name: string,
  protocol: Protocol = "ssh",
  extra: Partial<ConnectionNode> = {},
): ConnectionNode {
  return {
    id: name,
    type: "connection",
    name,
    description: "",
    settings: {},
    protocol,
    host: `${name}.lab`,
    ...extra,
  };
}

export function snapshot(children: TreeNode[], notices: Snapshot["notices"] = []): Snapshot {
  return { children, notices };
}

export function apiError(code: string, message = code): ApiError {
  return { code, message };
}

export function vaultStatus(partial: Partial<VaultStatus> = {}): VaultStatus {
  return {
    state: "none",
    reason: null,
    path: null,
    autoUnlock: false,
    autoUnlockIssue: null,
    ...partial,
  };
}

export function credential(partial: Partial<CredentialInfo> = {}): CredentialInfo {
  return {
    id: "cred",
    name: "cred",
    kind: "password",
    username: null,
    domain: null,
    notes: "",
    ...partial,
  };
}

export function dataFolder(partial: Partial<DataFolderInfo> = {}): DataFolderInfo {
  return {
    path: "/data",
    source: "default",
    changeable: true,
    restartRequired: false,
    existingFiles: [],
    ...partial,
  };
}

export function terminalSettings(partial: Partial<TerminalSettings> = {}): TerminalSettings {
  return {
    fontFamily: null,
    fontSize: 14,
    scrollback: 10000,
    closeOnExit: true,
    persistent: true,
    unsavedReason: null,
    ...partial,
  };
}

export function themeInfo(partial: Partial<ThemeInfo> = {}): ThemeInfo {
  return { theme: "system", persistent: true, unsavedReason: null, ...partial };
}

export function openTabsInfo(partial: Partial<OpenTabsInfo> = {}): OpenTabsInfo {
  return {
    reopen: true,
    persistent: true,
    unsavedReason: null,
    active: null,
    tabs: [],
    ...partial,
  };
}

export function autoLockInfo(partial: Partial<AutoLockInfo> = {}): AutoLockInfo {
  return { minutes: null, persistent: true, unsavedReason: null, ...partial };
}

export function updateStatus(partial: Partial<UpdateStatus> = {}): UpdateStatus {
  return {
    state: "idle",
    currentVersion: "0.4.0",
    version: null,
    notes: null,
    install: null,
    received: null,
    total: null,
    error: null,
    checkEnabled: true,
    skipped: false,
    unsavedReason: null,
    ...partial,
  };
}

export function syncStatus(partial: Partial<SyncStatus> = {}): SyncStatus {
  return {
    state: "off",
    lastSyncedAt: null,
    pendingChanges: 0,
    deviceName: null,
    hubUrl: null,
    findings: [],
    error: null,
    running: false,
    applied: 0,
    confirmation: null,
    ...partial,
  };
}

export function remoteEntry(name: string, partial: Partial<RemoteEntry> = {}): RemoteEntry {
  return { name, kind: "file", size: 0, modified: 0, ...partial };
}

export function remoteListing(
  entries: RemoteEntry[] = [],
  partial: Partial<RemoteListing> = {},
): RemoteListing {
  return {
    listing: 1,
    path: "/home/u",
    crumbs: ["/", "home", "u"],
    entries,
    truncated: false,
    leftOut: 0,
    ...partial,
  };
}

export function transferJob(id: number, partial: Partial<TransferJob> = {}): TransferJob {
  return {
    id,
    op: "upload",
    label: `Upload ${id}`,
    state: "waiting",
    filesDone: 0,
    filesTotal: 0,
    bytesDone: 0,
    bytesTotal: 0,
    current: "",
    error: null,
    report: [],
    moreLines: 0,
    question: null,
    ...partial,
  };
}

export function report(partial: Partial<Report> = {}): Report {
  return {
    counts: {
      folders: 0,
      ssh: 0,
      rdp: 0,
      credentials: 0,
      sharedCredentials: 0,
      skipped: 0,
      partial: 0,
      problems: 0,
    },
    skipped: [],
    partial: [],
    problems: [],
    ...partial,
  };
}

export function preview(partial: Partial<ImportPreview> = {}): ImportPreview {
  return {
    kind: "mremoteng",
    fileName: "confCons.xml",
    report: report(),
    backup: null,
    needsVault: false,
    vault: vaultStatus(),
    ...partial,
  };
}

function applyResult(children: TreeNode[]): ApplyResult {
  return { snapshot: snapshot(children), report: report(), restored: null };
}

type Calls = Record<keyof Api, unknown[][]>;

/** A scriptable `Api`: every method records its arguments; `impl` overrides behaviour. */
export function mockApi(initial: TreeNode[] = [], impl: Partial<Api> = {}) {
  const calls: Calls = {
    listTree: [],
    reloadTree: [],
    getNode: [],
    createFolder: [],
    createConnection: [],
    updateNode: [],
    moveNode: [],
    moveNodes: [],
    duplicateNode: [],
    deleteNode: [],
    vaultStatus: [],
    vaultCreate: [],
    vaultUnlock: [],
    vaultUnlockOlder: [],
    vaultLock: [],
    vaultChangePassword: [],
    vaultSetAutoUnlock: [],
    listCredentials: [],
    getCredential: [],
    createCredential: [],
    updateCredential: [],
    credentialUsage: [],
    deleteCredential: [],
    revealCredential: [],
    getDataFolder: [],
    chooseDataFolder: [],
    restartApp: [],
    openSession: [],
    quickParse: [],
    clipboardReadText: [],
    openQuickSession: [],
    restoreSession: [],
    getOpenTabs: [],
    setReopenTabs: [],
    saveOpenTabs: [],
    sessionInput: [],
    rdpInput: [],
    rdpClipboard: [],
    sessionResize: [],
    sessionAck: [],
    closeSession: [],
    reconnectSession: [],
    answerPrompt: [],
    resumeSession: [],
    openExternalUrl: [],
    getTerminalSettings: [],
    setTerminalSettings: [],
    getTheme: [],
    setTheme: [],
    getVaultAutoLock: [],
    setVaultAutoLock: [],
    noteActivity: [],
    importPick: [],
    importInspect: [],
    importApply: [],
    importCancel: [],
    exportConnections: [],
    exportBackup: [],
    exportMremoteng: [],
    syncStatus: [],
    syncSetup: [],
    syncPairingCode: [],
    syncJoin: [],
    syncNow: [],
    syncReseed: [],
    syncEditSecret: [],
    syncLeave: [],
    syncDismissFindings: [],
    updateStatus: [],
    updateCheck: [],
    updateInstall: [],
    updateSkip: [],
    setCheckForUpdates: [],
    updateOpenReleasePage: [],
    onUpdateStatus: [],
    onSyncStatus: [],
    onVaultStatus: [],
    sftpOpen: [],
    sftpNavigate: [],
    sftpNewFolder: [],
    sftpRename: [],
    sftpDelete: [],
    sftpDownload: [],
    sftpUpload: [],
    sftpUploadDropped: [],
    sftpCancel: [],
    sftpAnswer: [],
    sftpClearFinished: [],
    onFilesDrop: [],
  };
  const syncHandlers = new Set<(status: SyncStatus) => void>();
  const updateHandlers = new Set<(status: UpdateStatus) => void>();
  const vaultHandlers = new Set<(status: VaultStatus) => void>();
  const dropHandlers = new Set<(drop: DropNotice) => void>();
  let current = initial;
  const mutation = (id: string | null): Mutation => ({ id, snapshot: snapshot(current) });
  const api: Api = {
    listTree: async () => {
      calls.listTree.push([]);
      return impl.listTree ? impl.listTree() : snapshot(current);
    },
    reloadTree: async () => {
      calls.reloadTree.push([]);
      return impl.reloadTree ? impl.reloadTree() : snapshot(current);
    },
    getNode: async (id) => {
      calls.getNode.push([id]);
      if (impl.getNode) return impl.getNode(id);
      throw apiError("not_found");
    },
    createFolder: async (...args) => {
      calls.createFolder.push(args);
      return impl.createFolder ? impl.createFolder(...args) : mutation(null);
    },
    createConnection: async (...args) => {
      calls.createConnection.push(args);
      return impl.createConnection ? impl.createConnection(...args) : mutation(null);
    },
    updateNode: async (...args) => {
      calls.updateNode.push(args);
      return impl.updateNode ? impl.updateNode(...args) : mutation(args[0]);
    },
    moveNode: async (...args) => {
      calls.moveNode.push(args);
      return impl.moveNode ? impl.moveNode(...args) : mutation(args[0]);
    },
    moveNodes: async (...args) => {
      calls.moveNodes.push(args);
      return impl.moveNodes ? impl.moveNodes(...args) : mutation(null);
    },
    duplicateNode: async (...args) => {
      calls.duplicateNode.push(args);
      return impl.duplicateNode ? impl.duplicateNode(...args) : mutation(null);
    },
    deleteNode: async (...args) => {
      calls.deleteNode.push(args);
      return impl.deleteNode ? impl.deleteNode(...args) : mutation(null);
    },
    vaultStatus: async () => {
      calls.vaultStatus.push([]);
      return impl.vaultStatus ? impl.vaultStatus() : vaultStatus();
    },
    vaultCreate: async (...args) => {
      calls.vaultCreate.push(args);
      return impl.vaultCreate ? impl.vaultCreate(...args) : vaultStatus({ state: "unlocked" });
    },
    vaultUnlock: async (...args) => {
      calls.vaultUnlock.push(args);
      return impl.vaultUnlock ? impl.vaultUnlock(...args) : vaultStatus({ state: "unlocked" });
    },
    vaultUnlockOlder: async (...args) => {
      calls.vaultUnlockOlder.push(args);
      return impl.vaultUnlockOlder
        ? impl.vaultUnlockOlder(...args)
        : vaultStatus({ state: "unlocked" });
    },
    vaultLock: async () => {
      calls.vaultLock.push([]);
      return impl.vaultLock ? impl.vaultLock() : vaultStatus({ state: "locked" });
    },
    vaultChangePassword: async (...args) => {
      calls.vaultChangePassword.push(args);
      return impl.vaultChangePassword
        ? impl.vaultChangePassword(...args)
        : vaultStatus({ state: "unlocked" });
    },
    vaultSetAutoUnlock: async (...args) => {
      calls.vaultSetAutoUnlock.push(args);
      return impl.vaultSetAutoUnlock
        ? impl.vaultSetAutoUnlock(...args)
        : vaultStatus({ state: "unlocked" });
    },
    listCredentials: async () => {
      calls.listCredentials.push([]);
      return impl.listCredentials ? impl.listCredentials() : [];
    },
    getCredential: async (...args) => {
      calls.getCredential.push(args);
      if (impl.getCredential) return impl.getCredential(...args);
      throw apiError("not_found");
    },
    createCredential: async (...args) => {
      calls.createCredential.push(args);
      if (impl.createCredential) return impl.createCredential(...args);
      return credential({ name: args[0].name, kind: args[0].kind });
    },
    updateCredential: async (...args) => {
      calls.updateCredential.push(args);
      if (impl.updateCredential) return impl.updateCredential(...args);
      throw apiError("not_found");
    },
    credentialUsage: async (...args) => {
      calls.credentialUsage.push(args);
      return impl.credentialUsage ? impl.credentialUsage(...args) : [];
    },
    deleteCredential: async (...args) => {
      calls.deleteCredential.push(args);
      return impl.deleteCredential ? impl.deleteCredential(...args) : mutation(null);
    },
    revealCredential: async (...args) => {
      calls.revealCredential.push(args);
      if (impl.revealCredential) return impl.revealCredential(...args);
      throw apiError("not_found");
    },
    getDataFolder: async () => {
      calls.getDataFolder.push([]);
      return impl.getDataFolder ? impl.getDataFolder() : dataFolder();
    },
    chooseDataFolder: async () => {
      calls.chooseDataFolder.push([]);
      return impl.chooseDataFolder ? impl.chooseDataFolder() : null;
    },
    restartApp: async () => {
      calls.restartApp.push([]);
      if (impl.restartApp) await impl.restartApp();
    },
    openSession: async (...args) => {
      calls.openSession.push(args);
      return impl.openSession ? impl.openSession(...args) : "sid";
    },
    clipboardReadText: async () => {
      calls.clipboardReadText.push([]);
      return impl.clipboardReadText ? impl.clipboardReadText() : "";
    },
    quickParse: async (input) => {
      calls.quickParse.push([input]);
      if (impl.quickParse) return impl.quickParse(input);
      const m = /^(?:(ssh|rdp):\/\/)?(?:([^@]+)@)?([^:@]+)(?::(\d+))?$/.exec(input.trim());
      if (!m) throw apiError("quick_bad_target", "Not a valid target");
      const protocol = m[1] === "rdp" ? "rdp" : "ssh";
      return {
        protocol,
        host: m[3]!,
        port: m[4] ? Number(m[4]) : protocol === "rdp" ? 3389 : 22,
        user: m[2] ?? null,
      };
    },
    restoreSession: async (...args) => {
      calls.restoreSession.push(args);
      return impl.restoreSession ? impl.restoreSession(...args) : "sid";
    },
    getOpenTabs: async () => {
      calls.getOpenTabs.push([]);
      return impl.getOpenTabs ? impl.getOpenTabs() : openTabsInfo();
    },
    setReopenTabs: async (...args) => {
      calls.setReopenTabs.push(args);
      return impl.setReopenTabs ? impl.setReopenTabs(...args) : openTabsInfo({ reopen: args[0] });
    },
    saveOpenTabs: async (...args) => {
      calls.saveOpenTabs.push(args);
      if (impl.saveOpenTabs) await impl.saveOpenTabs(...args);
    },
    openQuickSession: async (...args) => {
      calls.openQuickSession.push(args);
      return impl.openQuickSession ? impl.openQuickSession(...args) : "sid";
    },
    sessionInput: async (...args) => {
      calls.sessionInput.push(args);
      if (impl.sessionInput) await impl.sessionInput(...args);
    },
    rdpInput: async (...args) => {
      calls.rdpInput.push(args);
      if (impl.rdpInput) await impl.rdpInput(...args);
    },
    rdpClipboard: async (...args) => {
      calls.rdpClipboard.push(args);
      if (impl.rdpClipboard) await impl.rdpClipboard(...args);
    },
    sessionResize: async (...args) => {
      calls.sessionResize.push(args);
      if (impl.sessionResize) await impl.sessionResize(...args);
    },
    sessionAck: async (...args) => {
      calls.sessionAck.push(args);
      if (impl.sessionAck) await impl.sessionAck(...args);
    },
    closeSession: async (...args) => {
      calls.closeSession.push(args);
      if (impl.closeSession) await impl.closeSession(...args);
    },
    reconnectSession: async (...args) => {
      calls.reconnectSession.push(args);
      if (impl.reconnectSession) await impl.reconnectSession(...args);
    },
    answerPrompt: async (...args) => {
      calls.answerPrompt.push(args);
      if (impl.answerPrompt) await impl.answerPrompt(...args);
    },
    resumeSession: async (...args) => {
      calls.resumeSession.push(args);
      if (impl.resumeSession) await impl.resumeSession(...args);
    },
    openExternalUrl: async (...args) => {
      calls.openExternalUrl.push(args);
      if (impl.openExternalUrl) await impl.openExternalUrl(...args);
    },
    getTerminalSettings: async () => {
      calls.getTerminalSettings.push([]);
      return impl.getTerminalSettings ? impl.getTerminalSettings() : terminalSettings();
    },
    setTerminalSettings: async (...args) => {
      calls.setTerminalSettings.push(args);
      return impl.setTerminalSettings
        ? impl.setTerminalSettings(...args)
        : terminalSettings(args[0]);
    },
    getTheme: async () => {
      calls.getTheme.push([]);
      return impl.getTheme ? impl.getTheme() : themeInfo();
    },
    setTheme: async (...args) => {
      calls.setTheme.push(args);
      return impl.setTheme ? impl.setTheme(...args) : themeInfo({ theme: args[0] as Theme });
    },
    getVaultAutoLock: async () => {
      calls.getVaultAutoLock.push([]);
      return impl.getVaultAutoLock ? impl.getVaultAutoLock() : autoLockInfo();
    },
    setVaultAutoLock: async (...args) => {
      calls.setVaultAutoLock.push(args);
      return impl.setVaultAutoLock
        ? impl.setVaultAutoLock(...args)
        : autoLockInfo({ minutes: args[0] });
    },
    noteActivity: async () => {
      calls.noteActivity.push([]);
      if (impl.noteActivity) await impl.noteActivity();
    },
    importPick: async (...args) => {
      calls.importPick.push(args);
      return impl.importPick ? impl.importPick(...args) : { fileName: "confCons.xml" };
    },
    importInspect: async (...args) => {
      calls.importInspect.push(args);
      return impl.importInspect ? impl.importInspect(...args) : preview();
    },
    importApply: async (...args) => {
      calls.importApply.push(args);
      return impl.importApply ? impl.importApply(...args) : applyResult(current);
    },
    importCancel: async () => {
      calls.importCancel.push([]);
      if (impl.importCancel) await impl.importCancel();
    },
    exportConnections: async () => {
      calls.exportConnections.push([]);
      return impl.exportConnections
        ? impl.exportConnections()
        : { fileName: "fernjo-connections.json", droppedCredentials: 0 };
    },
    exportBackup: async (...args) => {
      calls.exportBackup.push(args);
      return impl.exportBackup
        ? impl.exportBackup(...args)
        : { fileName: "fernjo-backup.fjbk", droppedCredentials: 0 };
    },
    exportMremoteng: async (...args) => {
      calls.exportMremoteng.push(args);
      return impl.exportMremoteng
        ? impl.exportMremoteng(...args)
        : { fileName: "fernjo-mremoteng.xml", report: report() };
    },
    syncStatus: async () => {
      calls.syncStatus.push([]);
      return impl.syncStatus ? impl.syncStatus() : syncStatus();
    },
    syncSetup: async (...args) => {
      calls.syncSetup.push(args);
      return impl.syncSetup ? impl.syncSetup(...args) : syncStatus({ state: "ok" });
    },
    syncPairingCode: async () => {
      calls.syncPairingCode.push([]);
      return impl.syncPairingCode ? impl.syncPairingCode() : "PAIRING-CODE";
    },
    syncJoin: async (...args) => {
      calls.syncJoin.push(args);
      return impl.syncJoin ? impl.syncJoin(...args) : syncStatus({ state: "ok" });
    },
    syncNow: async () => {
      calls.syncNow.push([]);
      return impl.syncNow ? impl.syncNow() : syncStatus({ state: "ok" });
    },
    syncReseed: async () => {
      calls.syncReseed.push([]);
      return impl.syncReseed ? impl.syncReseed() : syncStatus({ state: "ok" });
    },
    syncEditSecret: async (...args) => {
      calls.syncEditSecret.push(args);
      return impl.syncEditSecret ? impl.syncEditSecret(...args) : syncStatus({ state: "ok" });
    },
    syncLeave: async () => {
      calls.syncLeave.push([]);
      return impl.syncLeave ? impl.syncLeave() : syncStatus();
    },
    syncDismissFindings: async () => {
      calls.syncDismissFindings.push([]);
      if (impl.syncDismissFindings) await impl.syncDismissFindings();
    },
    updateStatus: async () => {
      calls.updateStatus.push([]);
      return impl.updateStatus ? impl.updateStatus() : updateStatus();
    },
    updateCheck: async (...args) => {
      calls.updateCheck.push(args);
      return impl.updateCheck ? impl.updateCheck(...args) : updateStatus({ state: "upToDate" });
    },
    updateInstall: async () => {
      calls.updateInstall.push([]);
      return impl.updateInstall ? impl.updateInstall() : updateStatus({ state: "installing" });
    },
    updateSkip: async () => {
      calls.updateSkip.push([]);
      return impl.updateSkip
        ? impl.updateSkip()
        : updateStatus({ state: "available", skipped: true });
    },
    setCheckForUpdates: async (...args) => {
      calls.setCheckForUpdates.push(args);
      return impl.setCheckForUpdates
        ? impl.setCheckForUpdates(...args)
        : updateStatus({ checkEnabled: args[0] });
    },
    updateOpenReleasePage: async () => {
      calls.updateOpenReleasePage.push([]);
      if (impl.updateOpenReleasePage) await impl.updateOpenReleasePage();
    },
    onUpdateStatus: async (handler) => {
      calls.onUpdateStatus.push([]);
      if (impl.onUpdateStatus) return impl.onUpdateStatus(handler);
      updateHandlers.add(handler);
      return () => void updateHandlers.delete(handler);
    },
    onSyncStatus: async (handler) => {
      calls.onSyncStatus.push([]);
      if (impl.onSyncStatus) return impl.onSyncStatus(handler);
      syncHandlers.add(handler);
      return () => void syncHandlers.delete(handler);
    },
    onVaultStatus: async (handler) => {
      calls.onVaultStatus.push([]);
      if (impl.onVaultStatus) return impl.onVaultStatus(handler);
      vaultHandlers.add(handler);
      return () => void vaultHandlers.delete(handler);
    },
    sftpOpen: async (...args) => {
      calls.sftpOpen.push(args);
      return impl.sftpOpen ? impl.sftpOpen(...args) : remoteListing();
    },
    sftpNavigate: async (...args) => {
      calls.sftpNavigate.push(args);
      return impl.sftpNavigate ? impl.sftpNavigate(...args) : remoteListing();
    },
    sftpNewFolder: async (...args) => {
      calls.sftpNewFolder.push(args);
      return impl.sftpNewFolder ? impl.sftpNewFolder(...args) : remoteListing();
    },
    sftpRename: async (...args) => {
      calls.sftpRename.push(args);
      return impl.sftpRename ? impl.sftpRename(...args) : remoteListing();
    },
    sftpDelete: async (...args) => {
      calls.sftpDelete.push(args);
      return impl.sftpDelete ? impl.sftpDelete(...args) : 1;
    },
    sftpDownload: async (...args) => {
      calls.sftpDownload.push(args);
      return impl.sftpDownload ? impl.sftpDownload(...args) : 1;
    },
    sftpUpload: async (...args) => {
      calls.sftpUpload.push(args);
      return impl.sftpUpload ? impl.sftpUpload(...args) : 1;
    },
    sftpUploadDropped: async (...args) => {
      calls.sftpUploadDropped.push(args);
      return impl.sftpUploadDropped ? impl.sftpUploadDropped(...args) : 1;
    },
    sftpCancel: async (...args) => {
      calls.sftpCancel.push(args);
      if (impl.sftpCancel) await impl.sftpCancel(...args);
    },
    sftpAnswer: async (...args) => {
      calls.sftpAnswer.push(args);
      if (impl.sftpAnswer) await impl.sftpAnswer(...args);
    },
    sftpClearFinished: async (...args) => {
      calls.sftpClearFinished.push(args);
      return impl.sftpClearFinished ? impl.sftpClearFinished(...args) : [];
    },
    onFilesDrop: async (handler) => {
      calls.onFilesDrop.push([]);
      if (impl.onFilesDrop) return impl.onFilesDrop(handler);
      dropHandlers.add(handler);
      return () => void dropHandlers.delete(handler);
    },
  };
  return {
    api,
    calls,
    /** Plays the part of Rust's `files-drop` event. */
    emitDrop(drop: DropNotice) {
      for (const h of [...dropHandlers]) h(drop);
    },
    /** Plays the part of Rust's `vault-status` event. */
    emitVault(status: VaultStatus) {
      for (const h of [...vaultHandlers]) h(status);
    },
    /** Plays the part of Rust's `update-status` event. */
    emitUpdate(status: UpdateStatus) {
      for (const h of [...updateHandlers]) h(status);
    },
    /** Plays the part of Rust's `sync-status` event. */
    emitSync(status: SyncStatus) {
      for (const h of [...syncHandlers]) h(status);
    },
    /** Changes what the default implementations return as the tree. */
    setTree(children: TreeNode[]) {
      current = children;
    },
  };
}

export function resolved(partial: Partial<ResolvedNode> & { id: string; name: string }) {
  const none = { local: null, effective: null, source: { kind: "default" as const } };
  const node: ResolvedNode = {
    kind: "connection",
    description: "",
    protocol: "ssh",
    host: "h.lab",
    username: none,
    port: { local: null, effective: 22, source: { kind: "default" } },
    keepaliveSecs: { local: null, effective: 30, source: { kind: "default" } },
    credential: none,
    domain: none,
    rdpResolution: { local: null, effective: { mode: "fit" }, source: { kind: "default" } },
    rdpColorDepth: { local: null, effective: 32, source: { kind: "default" } },
    rdpClipboard: { local: null, effective: true, source: { kind: "default" } },
    ...partial,
  };
  return node;
}

/** A promise that is resolved or rejected from the outside. */
export function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/**
 * A session store with one started tab whose events the test drives (prompts, state changes).
 * `emit` plays the part of Rust's session channel.
 */
export async function startedTab(impl: Partial<Api> = {}) {
  let handler: (e: SessionEvent | ArrayBuffer) => void = () => {};
  const mock = mockApi([], {
    ...impl,
    openSession: async (_nodeId, onEvent) => {
      handler = onEvent;
      return "sid";
    },
  });
  const sessions = new SessionStore(
    mock.api,
    (id) => id,
    () => true,
  );
  sessions.open("n1");
  const tab = sessions.tabs[0]!;
  sessions.attachTerminal(tab.id, { write() {}, size: () => ({ cols: 80, rows: 24 }) });
  await new Promise((r) => setTimeout(r, 0));
  return { sessions, tab, emit: (e: SessionEvent) => handler(e), ...mock };
}
