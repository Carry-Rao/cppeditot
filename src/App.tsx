import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  CircleAlert,
  FileCode2,
  FilePenLine,
  Files,
  FolderOpen,
  Hammer,
  Loader2,
  PanelBottom,
  Play,
  Plus,
  Save,
  Settings as SettingsIcon,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type * as Monaco from "monaco-editor";

import * as api from "./lib/api";
import {
  basename,
  dirname,
  isCppLike,
  isCppSource,
  joinPath,
  languageForPath,
  normalizePathKey,
} from "./lib/format";
import { monaco, rangeToMonacoRange, setLspCompletionEnabled, setMonacoTheme, uriForPath } from "./lib/monaco";
import type {
  AnalysisEntry,
  AnalysisResult,
  BuildRun,
  BottomTab,
  ClangdInfo,
  CompilerInfo,
  Diagnostic,
  InstallProgress,
  LspEvent,
  OpenDocument,
  PlatformInfo,
  PtyExitEvent,
  Settings,
  SideView,
  SuggestionDto,
} from "./lib/types";
import { BottomPanel } from "./components/BottomPanel";
import { ClangdPrompt } from "./components/ClangdPrompt";
import { EditorPane, type RevealRequest } from "./components/EditorPane";
import { canApplySuggestion, combineSuggestionCards } from "./lib/suggestionLogic";
import { Explorer } from "./components/Explorer";
import { SettingsModal } from "./components/SettingsModal";
import { SetupModal, type GccInstallMode } from "./components/SetupModal";
import { StatusBar } from "./components/StatusBar";
import { SuggestionsPanel } from "./components/SuggestionsPanel";

const DEFAULT_SETTINGS: Settings = {
  compilerPath: null,
  standard: "c++20",
  warningProfile: "standard",
  theme: "dark",
  fontSize: 14,
  autoAnalyze: true,
  disabledRules: ["P1"],
  clangdPath: null,
  lspEnabled: true,
  lastWorkspace: null,
  loadedCompilers: [],
};

const CPP_FILTERS = [
  { name: "C/C++ 源文件与头文件", extensions: ["cpp", "cc", "cxx", "h", "hpp", "hh", "hxx"] },
  { name: "所有文件", extensions: ["*"] },
];

type ToastKind = "info" | "success" | "error";

interface ToastItem {
  id: number;
  kind: ToastKind;
  message: string;
}

interface LspDiagnosticEntry {
  uri: string;
  version: number | null;
  diagnostics: Diagnostic[];
}

interface LspDesired {
  key: string;
  root: string;
  compilerPath: string;
  standard: string;
  warningProfile: string;
  clangdPath: string;
}

interface LspUiState {
  tone: "ok" | "busy" | "error" | "off";
  text: string;
}

function errorMessage(error: unknown): string {
  if (typeof error === "string") return error.replace(/^CANCELLED:\s*/, "已取消：");
  if (error instanceof Error) return error.message;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}

function isAnalyzableDoc(doc: OpenDocument): boolean {
  return doc.language === "cpp" && (doc.path === null || isCppLike(doc.path));
}

function isDirtyDoc(doc: OpenDocument): boolean {
  return doc.content !== doc.savedContent;
}

function versionMatches(version: number | null | undefined, doc: OpenDocument | null): boolean {
  return !doc || version == null || version === doc.version;
}

export default function App() {
  // -----------------------------------------------------------------------
  // State
  // -----------------------------------------------------------------------
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [booted, setBooted] = useState(false);
  const [bootError, setBootError] = useState<string | null>(null);
  const [platform, setPlatform] = useState<PlatformInfo | null>(null);
  const [compilers, setCompilers] = useState<CompilerInfo[]>([]);
  const [clangds, setClangds] = useState<ClangdInfo[]>([]);
  const [workspace, setWorkspace] = useState<{ root: string; entries: import("./lib/types").FileEntry[] } | null>(null);
  const [docs, setDocs] = useState<OpenDocument[]>([]);
  const [activeDocId, setActiveDocId] = useState<string | null>(null);
  const [cursor, setCursor] = useState<{ line: number; column: number } | null>(null);
  const [sideView, setSideView] = useState<SideView>("explorer");
  const [sidebarVisible, setSidebarVisible] = useState(true);
  const [bottomVisible, setBottomVisible] = useState(true);
  const [bottomTab, setBottomTab] = useState<BottomTab>("problems");
  const [analysisByDoc, setAnalysisByDoc] = useState<Record<string, AnalysisEntry | undefined>>({});
  const [lspDiagnostics, setLspDiagnostics] = useState<Record<string, LspDiagnosticEntry>>({});
  const [buildRuns, setBuildRuns] = useState<Record<string, BuildRun>>({});
  const [buildOutput, setBuildOutput] = useState("");
  const [buildStatus, setBuildStatus] = useState<"idle" | "compiling" | "success" | "error">("idle");
  const [compiling, setCompiling] = useState(false);
  const [lspStatus, setLspStatus] = useState<"off" | "starting" | "running" | "error">("off");
  const [lspError, setLspError] = useState<string | null>(null);
  const [lspRetryNonce, setLspRetryNonce] = useState(0);
  const [runId, setRunId] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [runText, setRunText] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [setupOpen, setSetupOpen] = useState(false);
  const [setupBusy, setSetupBusy] = useState(false);
  const [setupBusyMode, setSetupBusyMode] = useState<GccInstallMode>(null);
  const [setupProgress, setSetupProgress] = useState<InstallProgress | null>(null);
  const [setupError, setSetupError] = useState<string | null>(null);
  const [clangdPromptOpen, setClangdPromptOpen] = useState(false);
  const [clangdBusy, setClangdBusy] = useState(false);
  const [clangdProgress, setClangdProgress] = useState<InstallProgress | null>(null);
  const [clangdError, setClangdError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [revealRequest, setRevealRequest] = useState<RevealRequest | null>(null);

  // -----------------------------------------------------------------------
  // Refs mirrored from state (so async callbacks never read stale React state)
  // -----------------------------------------------------------------------
  const settingsRef = useRef(settings);
  const settingsSaveSeqRef = useRef(0);
  const compilersRef = useRef(compilers);
  const clangdsRef = useRef(clangds);
  const workspaceRef = useRef(workspace);
  const docsRef = useRef(docs);
  const activeDocIdRef = useRef(activeDocId);
  const activeDocRef = useRef<OpenDocument | null>(null);
  const analysisRef = useRef(analysisByDoc);
  const lspDiagnosticsRef = useRef(lspDiagnostics);
  const buildRunsRef = useRef(buildRuns);
  const lspStatusRef = useRef(lspStatus);
  const runIdRef = useRef(runId);
  const runningRef = useRef(running);
  const editorRef = useRef<Monaco.editor.IStandaloneCodeEditor | null>(null);
  const compileInFlightRef = useRef(false);
  const docSeqRef = useRef(0);
  const untitledSeqRef = useRef(0);
  const runSeqRef = useRef(0);
  const revealSeqRef = useRef(0);
  const toastSeqRef = useRef(0);
  const closingWindowRef = useRef(false);
  const saveDocumentRef = useRef<(docId: string, force?: boolean) => Promise<boolean>>(async () => false);
  const shortcutActionsRef = useRef<{
    save: () => void;
    saveAs: () => void;
    openFile: () => void;
    newUntitled: () => void;
    compile: (runAfter: boolean) => void;
    stop: () => void;
    openSettings: () => void;
    closeActiveDoc: () => void;
  } | null>(null);
  const installTargetRef = useRef<"gcc" | "clangd" | null>(null);
  const analysisTimersRef = useRef<Record<string, number>>({});
  const lspChangeTimersRef = useRef<Map<string, number>>(new Map());
  const lspQueueRef = useRef<Promise<void>>(Promise.resolve());
  const lspDesiredRef = useRef<LspDesired | null>(null);
  const lspActiveRef = useRef<LspDesired | null>(null);
  const openedLspUrisRef = useRef<Set<string>>(new Set());

  const activeDoc = docs.find((doc) => doc.id === activeDocId) ?? null;
  const effectiveCompiler = compilers.find((c) => c.path === settings.compilerPath) ?? compilers[0] ?? null;
  const effectiveClangd = clangds.find((c) => c.path === settings.clangdPath) ?? clangds[0] ?? null;

  const cppOpenDocs = docs.filter((doc) => doc.path && isCppLike(doc.path));
  let lspDesired: LspDesired | null = null;
  if (booted && settings.lspEnabled && effectiveCompiler && effectiveClangd && cppOpenDocs.length > 0) {
    const root = workspace?.root ?? dirname(cppOpenDocs[0].path as string);
    lspDesired = {
      key: JSON.stringify([root, effectiveCompiler.path, settings.standard, settings.warningProfile, effectiveClangd.path]),
      root,
      compilerPath: effectiveCompiler.path,
      standard: settings.standard,
      warningProfile: settings.warningProfile,
      clangdPath: effectiveClangd.path,
    };
  }
  const lspDesiredKey = lspDesired?.key ?? "";

  // Keep refs in sync every render as well.
  settingsRef.current = settings;
  compilersRef.current = compilers;
  clangdsRef.current = clangds;
  workspaceRef.current = workspace;
  docsRef.current = docs;
  activeDocIdRef.current = activeDocId;
  activeDocRef.current = activeDoc;
  analysisRef.current = analysisByDoc;
  lspDiagnosticsRef.current = lspDiagnostics;
  buildRunsRef.current = buildRuns;
  lspStatusRef.current = lspStatus;
  runIdRef.current = runId;
  runningRef.current = running;
  lspDesiredRef.current = lspDesired;

  // -----------------------------------------------------------------------
  // Stable helpers
  // -----------------------------------------------------------------------
  const showToast = useCallback((message: string, kind: ToastKind = "info") => {
    const id = ++toastSeqRef.current;
    setToasts((prev) => [...prev.slice(-3), { id, kind, message }]);
    window.setTimeout(
      () => setToasts((prev) => prev.filter((toast) => toast.id !== id)),
      kind === "error" ? 7000 : 4500,
    );
  }, []);

  const updateSettings = useCallback(
    async (patch: Partial<Settings>) => {
      const next = { ...settingsRef.current, ...patch };
      settingsRef.current = next;
      setSettings(next);
      const sequence = ++settingsSaveSeqRef.current;
      try {
        const saved = await api.saveSettings(next);
        if (sequence === settingsSaveSeqRef.current) {
          settingsRef.current = saved;
          setSettings(saved);
        }
      } catch (error) {
        showToast(`保存设置失败：${errorMessage(error)}`, "error");
      }
    },
    [showToast],
  );

  function updateDocs(updater: (previous: OpenDocument[]) => OpenDocument[]) {
    const next = updater(docsRef.current);
    docsRef.current = next;
    setDocs(next);
  }

  function storeAnalysisEntry(docId: string, entry: AnalysisEntry) {
    const next = { ...analysisRef.current, [docId]: entry };
    analysisRef.current = next;
    setAnalysisByDoc(next);
  }

  function removeAnalysisEntry(docId: string) {
    if (!(docId in analysisRef.current)) return;
    const next = { ...analysisRef.current };
    delete next[docId];
    analysisRef.current = next;
    setAnalysisByDoc(next);
  }

  function storeBuildRun(key: string, run: BuildRun) {
    const next = { ...buildRunsRef.current, [key]: run };
    buildRunsRef.current = next;
    setBuildRuns(next);
  }

  function clearBuildRun(key: string) {
    if (!(key in buildRunsRef.current)) return;
    const next = { ...buildRunsRef.current };
    delete next[key];
    buildRunsRef.current = next;
    setBuildRuns(next);
  }

  function clearBuildRuns() {
    buildRunsRef.current = {};
    setBuildRuns({});
  }

  function clearLspDiagnostics() {
    lspDiagnosticsRef.current = {};
    setLspDiagnostics({});
  }

  function updateLspStatus(next: "off" | "starting" | "running" | "error") {
    lspStatusRef.current = next;
    setLspStatus(next);
  }

  function activateDoc(id: string) {
    const doc = docsRef.current.find((item) => item.id === id);
    if (!doc) return;
    activeDocIdRef.current = id;
    setActiveDocId(id);
    if (isAnalyzableDoc(doc) && settingsRef.current.autoAnalyze) {
      const entry = analysisRef.current[id];
      if (!entry || entry.docVersion !== doc.version) {
        scheduleAnalysis(doc, 150);
      }
    }
  }

  function revealAt(uri: string, line: number, column: number) {
    setRevealRequest({ uri, line, column, nonce: ++revealSeqRef.current });
  }

  function disposeModel(uri: string) {
    if (docsRef.current.some((doc) => doc.uri === uri)) return;
    const model = monaco.editor.getModel(monaco.Uri.parse(uri));
    if (model) model.dispose();
  }

  // -----------------------------------------------------------------------
  // Analysis
  // -----------------------------------------------------------------------
  function scheduleAnalysis(doc: OpenDocument, delay: number) {
    const existing = analysisTimersRef.current[doc.id];
    if (existing) window.clearTimeout(existing);
    delete analysisTimersRef.current[doc.id];
    if (!settingsRef.current.autoAnalyze || !isAnalyzableDoc(doc)) return;
    analysisTimersRef.current[doc.id] = window.setTimeout(() => {
      delete analysisTimersRef.current[doc.id];
      const current = docsRef.current.find((item) => item.id === doc.id);
      if (!current || !settingsRef.current.autoAnalyze) return;
      void runAnalysis(current);
    }, delay);
  }

  async function runAnalysis(doc: OpenDocument) {
    try {
      const result = await api.analyzeSource(doc.path, doc.content, doc.version);
      if (!docsRef.current.some((item) => item.id === doc.id)) return;
      const previous = analysisRef.current[doc.id];
      if (previous && previous.docVersion > doc.version) return;
      storeAnalysisEntry(doc.id, { docVersion: doc.version, result });
    } catch (error) {
      if (docsRef.current.some((item) => item.id === doc.id)) {
        storeAnalysisEntry(doc.id, {
          docVersion: doc.version,
          result: { suggestions: [], parseError: false, tooLarge: false },
        });
      }
      console.warn("analysis failed", error);
    }
  }

  // -----------------------------------------------------------------------
  // File operations
  // -----------------------------------------------------------------------
  async function refreshWorkspaceEntries() {
    const currentWorkspace = workspaceRef.current;
    if (!currentWorkspace) return;
    const entries = await api.listDir(currentWorkspace.root);
    const next = { ...currentWorkspace, entries };
    workspaceRef.current = next;
    setWorkspace(next);
  }

  async function openPath(path: string, grant: boolean, line?: number, column?: number) {
    try {
      if (grant) await api.grantFile(path);
      const file = await api.readFile(path);
      const canonicalPath = file.path;
      const existing = docsRef.current.find(
        (doc) => doc.path && normalizePathKey(doc.path) === normalizePathKey(canonicalPath),
      );
      if (existing) {
        activateDoc(existing.id);
        if (line != null) revealAt(existing.uri, line, column ?? 0);
        return;
      }
      const id = `doc-${++docSeqRef.current}`;
      const language = languageForPath(canonicalPath);
      const doc: OpenDocument = {
        id,
        path: canonicalPath,
        uri: uriForPath(canonicalPath),
        name: basename(canonicalPath),
        content: file.content,
        savedContent: file.content,
        eol: file.eol,
        bom: file.bom,
        mtimeMs: file.mtimeMs,
        version: 1,
        language,
      };
      updateDocs((previous) => [...previous, doc]);
      activateDoc(id);
      if (line != null) revealAt(doc.uri, line, column ?? 0);
      if (isAnalyzableDoc(doc)) scheduleAnalysis(doc, 0);
    } catch (error) {
      showToast(`无法打开 ${basename(path)}：${errorMessage(error)}`, "error");
    }
  }

  function newUntitled() {
    const id = `doc-${++docSeqRef.current}`;
    const number = ++untitledSeqRef.current;
    const doc: OpenDocument = {
      id,
      path: null,
      uri: `inmemory://cppeditor/${id}.cpp`,
      name: `未命名-${number}.cpp`,
      content: "",
      savedContent: "",
      eol: "\n",
      bom: false,
      mtimeMs: null,
      version: 1,
      language: "cpp",
    };
    updateDocs((previous) => [...previous, doc]);
    activateDoc(id);
    scheduleAnalysis(doc, 0);
  }

  async function handleOpenFolder() {
    try {
      const selected = await openDialog({ directory: true, multiple: false, title: "打开 C++ 工作区" });
      if (typeof selected !== "string") return;
      const granted = await api.grantWorkspace(selected);
      setWorkspace(granted);
      workspaceRef.current = granted;
      await updateSettings({ lastWorkspace: granted.root });
    } catch (error) {
      showToast(`无法打开文件夹：${errorMessage(error)}`, "error");
    }
  }

  async function handleOpenFileDialog() {
    try {
      const selected = await openDialog({ multiple: true, directory: false, title: "打开文件", filters: CPP_FILTERS });
      const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
      for (const path of paths) {
        await openPath(path, true);
      }
    } catch (error) {
      showToast(`无法打开文件：${errorMessage(error)}`, "error");
    }
  }

  async function refreshCompilerList(extra?: CompilerInfo[]): Promise<CompilerInfo[]> {
    let list = await api.detectCompilers();
    if (extra) {
      for (const item of extra) {
        if (!list.some((compiler) => compiler.path === item.path)) list = [...list, item];
      }
    }
    list = [...list].sort((a, b) => {
      const rank = { system: 0, systemManaged: 1, local: 2, loaded: 3 } as Record<string, number>;
      return (
        (rank[a.source] ?? 9) - (rank[b.source] ?? 9) ||
        (a.family === "gcc" ? 0 : 1) - (b.family === "gcc" ? 0 : 1) ||
        (b.versionTuple[0] - a.versionTuple[0]) ||
        (b.versionTuple[1] - a.versionTuple[1]) ||
        (b.versionTuple[2] - a.versionTuple[2])
      );
    });
    compilersRef.current = list;
    setCompilers(list);
    return list;
  }

  async function refreshClangdList(extra?: ClangdInfo[]): Promise<ClangdInfo[]> {
    let list = await api.detectClangd();
    if (extra) {
      for (const item of extra) {
        if (!list.some((entry) => entry.path === item.path)) list = [...list, item];
      }
    }
    clangdsRef.current = list;
    setClangds(list);
    return list;
  }

  async function handlePickCompilerDirectory() {
    try {
      const selected = await openDialog({ directory: true, multiple: false, title: "选择工具链目录" });
      if (typeof selected !== "string") return;
      setSetupError(null);
      const found = await api.loadToolchainDir(selected);
      const chosen = found[0];
      const loadedCompilers = Array.from(new Set([...settingsRef.current.loadedCompilers, chosen.path]));
      await updateSettings({ compilerPath: chosen.path, loadedCompilers });
      await refreshCompilerList([chosen]);
      setSetupOpen(false);
      showToast(`已加载 ${chosen.label}`, "success");
    } catch (error) {
      setSetupError(errorMessage(error));
    }
  }

  async function handleInstallCompiler(mode: "local" | "system") {
    if (setupBusy) return;
    installTargetRef.current = "gcc";
    setSetupBusy(true);
    setSetupBusyMode(mode);
    setSetupError(null);
    setSetupProgress(null);
    try {
      const compiler = await api.installToolchain(mode);
      await refreshCompilerList([compiler]);
      await updateSettings({ compilerPath: compiler.path });
      setSetupOpen(false);
      showToast(mode === "system" ? `系统安装完成：${compiler.label}` : `本地安装完成：${compiler.label}`, "success");
    } catch (error) {
      setSetupError(errorMessage(error));
    } finally {
      installTargetRef.current = null;
      setSetupBusy(false);
      setSetupBusyMode(null);
      setSetupProgress(null);
    }
  }

  async function handleInstallClangd() {
    if (clangdBusy) return;
    installTargetRef.current = "clangd";
    setClangdBusy(true);
    setClangdError(null);
    setClangdProgress(null);
    try {
      const info = await api.installClangd();
      await refreshClangdList([info]);
      await updateSettings({ clangdPath: info.path, lspEnabled: true });
      setClangdPromptOpen(false);
      setClangdError(null);
      showToast(`clangd ${info.version} 已启用`, "success");
    } catch (error) {
      setClangdError(errorMessage(error));
    } finally {
      installTargetRef.current = null;
      setClangdBusy(false);
      setClangdProgress(null);
    }
  }

  async function handlePickClangd(fromPrompt: boolean) {
    try {
      const selected = await openDialog({ multiple: false, directory: false, title: "选择 clangd 可执行文件" });
      if (typeof selected !== "string") return;
      setClangdError(null);
      const info = await api.validateClangd(selected);
      const list = await refreshClangdList([info]);
      await updateSettings({ clangdPath: info.path, lspEnabled: true });
      if (fromPrompt) setClangdPromptOpen(false);
      if (!list.some((entry) => entry.path === info.path)) {
        showToast("clangd 验证成功，但重新探测时没有再次找到它；仍会尝试使用所选路径。", "info");
      } else {
        showToast(`使用 clangd ${info.version}`, "success");
      }
    } catch (error) {
      setClangdError(errorMessage(error));
    }
  }

  async function handleSkipClangd() {
    setClangdPromptOpen(false);
    setClangdError(null);
    await updateSettings({ lspEnabled: false });
  }

  function handleCancelInstall() {
    void api.cancelInstall().catch(() => undefined);
  }

  async function handleSave() {
    const doc = activeDocRef.current;
    if (!doc) return;
    await saveDocument(doc.id);
  }

  async function handleSaveAs() {
    const doc = activeDocRef.current;
    if (!doc) return;
    await saveDocumentAs(doc.id);
  }

  async function handleCloseActiveDoc() {
    const id = activeDocIdRef.current;
    if (id) await closeDoc(id);
  }

  async function saveDocument(docId: string, force = false): Promise<boolean> {
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc) return false;
    if (!doc.path) return saveDocumentAs(docId);
    const path = doc.path;
    try {
      const result = await api.writeFile(path, doc.content, doc.eol, doc.bom, force ? null : doc.mtimeMs);
      updateDocs((previous) =>
        previous.map((item) =>
          item.id === docId
            ? { ...item, savedContent: doc.content, mtimeMs: result.mtimeMs }
            : item,
        ),
      );
      return true;
    } catch (error) {
      const message = errorMessage(error);
      if (!force && message.startsWith("CONFLICT:")) {
        const overwrite = window.confirm(
          `文件“${doc.name}”在磁盘上已被外部修改。\n\n点击“确定”覆盖磁盘文件，点击“取消”放弃保存。`,
        );
        if (overwrite) return saveDocument(docId, true);
        return false;
      }
      showToast(`保存“${doc.name}”失败：${message}`, "error");
      return false;
    }
  }

  async function saveDocumentAs(docId: string): Promise<boolean> {
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc) return false;
    const currentWorkspace = workspaceRef.current;
    const defaultPath = doc.path ?? (currentWorkspace ? joinPath(currentWorkspace.root, doc.name) : doc.name);
    let selected: string | null = null;
    try {
      selected = await saveDialog({ title: "另存为", defaultPath, filters: CPP_FILTERS });
    } catch (error) {
      showToast(`无法打开保存对话框：${errorMessage(error)}`, "error");
      return false;
    }
    if (!selected) return false;
    if (
      docsRef.current.some(
        (item) => item.id !== docId && item.path && normalizePathKey(item.path) === normalizePathKey(selected as string),
      )
    ) {
      showToast("该文件已经在另一个标签页中打开，请先关闭那个标签。", "error");
      return false;
    }
    try {
      await api.grantFile(selected);
      const result = await api.writeFile(selected, doc.content, doc.eol, doc.bom, null);
      const newPath = result.path;
      const newUri = uriForPath(newPath);
      const oldUri = doc.uri;
      if (doc.path) clearBuildRun(normalizePathKey(doc.path));
      if (oldUri !== newUri) {
        if (lspStatusRef.current === "running" && openedLspUrisRef.current.has(oldUri)) {
          openedLspUrisRef.current.delete(oldUri);
          void api.lspClose(oldUri).catch(() => undefined);
        }
        openedLspUrisRef.current.delete(newUri);
      }
      updateDocs((previous) =>
        previous.map((item) =>
          item.id === docId
            ? {
                ...item,
                path: newPath,
                uri: newUri,
                name: basename(newPath),
                savedContent: item.content,
                mtimeMs: result.mtimeMs,
                language: languageForPath(newPath),
              }
            : item,
        ),
      );
      if (oldUri !== newUri) {
        window.setTimeout(() => disposeModel(oldUri), 120);
      }
      window.setTimeout(() => {
        const updated = docsRef.current.find((item) => item.id === docId);
        if (updated) scheduleAnalysis(updated, 0);
      }, 0);
      showToast(`已保存 ${basename(newPath)}`, "success");
      void refreshWorkspaceEntries().catch(() => undefined);
      return true;
    } catch (error) {
      showToast(`保存“${doc.name}”失败：${errorMessage(error)}`, "error");
      return false;
    }
  }

  async function confirmCloseDoc(docId: string): Promise<boolean> {
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc) return false;
    if (!isDirtyDoc(doc)) return true;
    if (window.confirm(`“${doc.name}”有未保存的修改。要先保存再关闭吗？`)) {
      return saveDocument(docId);
    }
    return window.confirm(`不保存“${doc.name}”的修改并关闭？`);
  }

  async function closeDoc(docId: string) {
    const current = docsRef.current.find((item) => item.id === docId);
    if (!current) return;
    const shouldClose = await confirmCloseDoc(docId);
    if (!shouldClose) return;
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc) return;
    const existingTimer = analysisTimersRef.current[docId];
    if (existingTimer) window.clearTimeout(existingTimer);
    delete analysisTimersRef.current[docId];
    const lspTimer = lspChangeTimersRef.current.get(doc.uri);
    if (lspTimer) window.clearTimeout(lspTimer);
    lspChangeTimersRef.current.delete(doc.uri);
    if (lspStatusRef.current === "running" && openedLspUrisRef.current.has(doc.uri)) {
      openedLspUrisRef.current.delete(doc.uri);
      void api.lspClose(doc.uri).catch(() => undefined);
    } else {
      openedLspUrisRef.current.delete(doc.uri);
    }
    if (doc.path) {
      clearBuildRun(normalizePathKey(doc.path));
      removeLspDiagnosticsForFile(doc.path);
    }
    removeAnalysisEntry(docId);
    const remaining = docsRef.current.filter((item) => item.id !== docId);
    updateDocs(() => remaining);
    if (activeDocIdRef.current === docId) {
      const nextActive = remaining[remaining.length - 1] ?? null;
      activeDocIdRef.current = nextActive?.id ?? null;
      setActiveDocId(nextActive?.id ?? null);
      if (!nextActive) setCursor(null);
    }
    window.setTimeout(() => disposeModel(doc.uri), 80);
  }

  function removeLspDiagnosticsForFile(path: string) {
    const key = normalizePathKey(path);
    if (!(key in lspDiagnosticsRef.current)) return;
    const next = { ...lspDiagnosticsRef.current };
    delete next[key];
    lspDiagnosticsRef.current = next;
    setLspDiagnostics(next);
  }

  // -----------------------------------------------------------------------
  // LSP document synchronization
  // -----------------------------------------------------------------------
  function clearLspChangeTimer(uri: string) {
    const existing = lspChangeTimersRef.current.get(uri);
    if (existing) window.clearTimeout(existing);
    lspChangeTimersRef.current.delete(uri);
  }

  function clearAllLspChangeTimers() {
    for (const timer of lspChangeTimersRef.current.values()) window.clearTimeout(timer);
    lspChangeTimersRef.current.clear();
  }

  function scheduleLspChange(docId: string, delay = 120) {
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc || !doc.path || lspStatusRef.current !== "running") return;
    if (!openedLspUrisRef.current.has(doc.uri)) return;
    clearLspChangeTimer(doc.uri);
    const timer = window.setTimeout(() => {
      lspChangeTimersRef.current.delete(doc.uri);
      void flushLspChange(docId, 0);
    }, delay);
    lspChangeTimersRef.current.set(doc.uri, timer);
  }

  async function flushLspChange(docId: string, attempt: number) {
    const doc = docsRef.current.find((item) => item.id === docId);
    if (!doc || lspStatusRef.current !== "running" || !openedLspUrisRef.current.has(doc.uri)) return;
    try {
      await api.lspChange(doc.uri, doc.content, doc.version);
    } catch (error) {
      const message = errorMessage(error);
      if (attempt === 0 && message.includes("尚未打开")) {
        window.setTimeout(() => void flushLspChange(docId, 1), 300);
      } else if (lspStatusRef.current === "running") {
        console.warn("lsp change failed", message);
      }
    }
  }

  function handleContentChange(value: string) {
    const current = activeDocRef.current;
    if (!current) return;
    if (current.content === value) return;
    const next: OpenDocument = { ...current, content: value, version: current.version + 1 };
    updateDocs((previous) => previous.map((doc) => (doc.id === current.id ? next : doc)));
    if (current.path) clearBuildRun(normalizePathKey(current.path));
    if (isAnalyzableDoc(next)) {
      scheduleAnalysis(next, 500);
      if (lspStatusRef.current === "running") scheduleLspChange(next.id, 120);
    }
  }

  // -----------------------------------------------------------------------
  // Build and run
  // -----------------------------------------------------------------------
  async function handleCompile(runAfter: boolean) {
    const initial = activeDocRef.current;
    if (!initial) {
      showToast("请先打开或新建一个 C++ 源文件。", "info");
      return;
    }
    if (initial.language !== "cpp") {
      showToast("只能编译 C++ 文件。", "info");
      return;
    }
    if (initial.path && !isCppSource(initial.path)) {
      showToast("头文件不能直接编译，请在 .cpp 源文件中按 F5 或点击运行。", "info");
      return;
    }
    if (!effectiveCompiler) {
      setSetupError(null);
      setSetupOpen(true);
      return;
    }
    if (compileInFlightRef.current) return;
    if (runningRef.current) {
      showToast("程序正在运行，请先停止后再编译。", "info");
      return;
    }
    compileInFlightRef.current = true;
    setCompiling(true);
    setBuildStatus("compiling");
    setBuildOutput("正在编译…");
    setBottomVisible(true);
    setBottomTab("output");
    try {
      let current = initial;
      if (!current.path) {
        const saved = await saveDocumentAs(current.id);
        if (!saved) {
          setBuildStatus("idle");
          setBuildOutput("");
          return;
        }
        current = docsRef.current.find((doc) => doc.id === current.id) ?? current;
      } else if (isDirtyDoc(current)) {
        const saved = await saveDocument(current.id);
        if (!saved) {
          setBuildStatus("idle");
          setBuildOutput("");
          return;
        }
        current = docsRef.current.find((doc) => doc.id === current.id) ?? current;
      }
      if (!current.path || !isCppSource(current.path)) {
        setBuildStatus("idle");
        setBuildOutput("");
        showToast("当前文件不是可编译的 .cpp/.cc/.cxx 源文件。", "info");
        return;
      }
      const compilerPath = effectiveCompiler.path;
      const standard = settingsRef.current.standard;
      const warningProfile = settingsRef.current.warningProfile;
      const versionAtBuild = current.version;
      const sourcePath = current.path;
      const result = await api.buildFile(sourcePath, compilerPath, standard, warningProfile);
      const latest = docsRef.current.find((doc) => doc.id === current.id);
      if (!latest || latest.version !== versionAtBuild) {
        setBuildStatus("idle");
        setBuildOutput("编译期间源文件发生了变化，已丢弃旧构建结果，请重新编译。");
        showToast("编译期间文件被修改，请重新编译。", "info");
        return;
      }
      const commandLine = result.command?.length ? `$ ${result.command.join(" ")}\n\n` : "";
      const output = result.output.trim() || (result.success ? "编译成功，未产生警告或错误。" : "编译失败（编译器没有输出）。");
      setBuildOutput(`${commandLine}${output}`);
      setBuildStatus(result.success ? "success" : "error");
      storeBuildRun(normalizePathKey(sourcePath), {
        sourcePath,
        docVersion: versionAtBuild,
        diagnostics: result.diagnostics,
        success: result.success,
      });
      if (!result.success) {
        setBottomVisible(true);
        setBottomTab("problems");
        showToast("编译失败，请查看“问题”面板。", "error");
        return;
      }
      if (!runAfter) {
        const hasProblems = result.diagnostics.some(
          (diagnostic) => diagnostic.severity === "error" || diagnostic.severity === "warning",
        );
        setBottomTab(hasProblems ? "problems" : "output");
        return;
      }
      if (!result.binary) {
        showToast("编译成功，但没有找到可执行文件。", "error");
        return;
      }
      const newRunId = `run-${Date.now()}-${runSeqRef.current++}`;
      runIdRef.current = newRunId;
      runningRef.current = true;
      // Commit the new run id to the terminal before the process can write. Very fast
      // programs otherwise emit pty-data before RunTerminal's refs see the new id.
      flushSync(() => {
        setRunId(newRunId);
        setRunning(true);
        setRunText("运行中");
        setBottomVisible(true);
        setBottomTab("run");
      });
      try {
        await api.runProgram(result.binary, dirname(sourcePath), compilerPath, newRunId);
      } catch (error) {
        if (runIdRef.current === newRunId) {
          setRunning(false);
          runningRef.current = false;
          setRunText("启动失败");
          showToast(`无法运行程序：${errorMessage(error)}`, "error");
        }
      }
    } catch (error) {
      setBuildStatus("error");
      setBuildOutput(`无法编译：${errorMessage(error)}`);
      showToast(`编译失败：${errorMessage(error)}`, "error");
    } finally {
      compileInFlightRef.current = false;
      setCompiling(false);
    }
  }

  async function handleStopRun() {
    const currentRun = runIdRef.current;
    if (!currentRun) return;
    try {
      await api.runStop(currentRun);
    } catch (error) {
      showToast(`停止程序失败：${errorMessage(error)}`, "error");
    }
    setRunning(false);
    runningRef.current = false;
    setRunText("已停止");
  }

  // -----------------------------------------------------------------------
  // LSP lifecycle
  // -----------------------------------------------------------------------
  function retryLsp() {
    setLspError(null);
    setLspRetryNonce((value) => value + 1);
  }

  function openDiagnostic(diagnostic: Diagnostic) {
    const targetKey = normalizePathKey(diagnostic.file);
    const existing = docsRef.current.find(
      (doc) => doc.path && normalizePathKey(doc.path) === targetKey,
    );
    if (existing) {
      activateDoc(existing.id);
      revealAt(existing.uri, diagnostic.range.start.line, diagnostic.range.start.character);
      return;
    }
    void openPath(diagnostic.file, false, diagnostic.range.start.line, diagnostic.range.start.character);
  }

  function applySuggestion(card: SuggestionDto) {
    const doc = activeDocRef.current;
    const editor = editorRef.current;
    if (!doc || !editor || !card.edit) {
      showToast("当前建议没有可自动应用的修改。", "info");
      return;
    }
    if (!canApplySuggestion(card, doc.version)) {
      showToast("这条建议需要手动核对，或文件已经变化，请重新分析后再试。", "info");
      return;
    }
    const currentUri = doc.uri;
    if (editor.getModel()?.uri.toString() !== currentUri) {
      showToast("请先回到对应文件的编辑器再应用建议。", "info");
      return;
    }
    editor.executeEdits("cppeditor", [
      { range: rangeToMonacoRange(card.edit.range), text: card.edit.newText, forceMoveMarkers: true },
    ]);
    editor.pushUndoStop();
    editor.focus();
    showToast(`已应用建议：${card.title}（可用 Ctrl+Z 撤销）`, "success");
  }

  async function copySuggestion(card: SuggestionDto) {
    if (!card.edit) return;
    try {
      await navigator.clipboard.writeText(card.edit.newText);
      showToast("建议代码已复制到剪贴板。", "success");
    } catch (error) {
      showToast(`复制失败：${errorMessage(error)}`, "error");
    }
  }

  function jumpToSuggestion(card: SuggestionDto) {
    const doc = activeDocRef.current;
    if (!doc) return;
    revealAt(doc.uri, card.range.start.line, card.range.start.character);
    setSideView("suggestions");
  }

  function handleOpenSettings() {
    setSettingsOpen(true);
  }

  function handleOpenSetupFromSettings() {
    setSettingsOpen(false);
    setSetupError(null);
    setSetupOpen(true);
  }

  function handleCompilerClick() {
    if (!effectiveCompiler) {
      setSetupError(null);
      setSetupOpen(true);
      return;
    }
    setSettingsOpen(true);
  }

  function handleLspClick() {
    if (settings.lspEnabled && effectiveCompiler && !effectiveClangd) {
      setClangdPromptOpen(true);
      return;
    }
    if (lspStatus === "error") {
      retryLsp();
      return;
    }
    setSettingsOpen(true);
  }

  // -----------------------------------------------------------------------
  // Effects
  // -----------------------------------------------------------------------
  useEffect(() => {
    let cancelled = false;
    async function boot() {
      try {
        const [loadedSettings, info] = await Promise.all([api.getSettings(), api.getPlatformInfo()]);
        if (cancelled) return;
        settingsRef.current = loadedSettings;
        setSettings(loadedSettings);
        setPlatform(info);

        let foundCompilers = await api.detectCompilers();
        let foundClangds = await api.detectClangd();
        if (cancelled) return;

        if (loadedSettings.lastWorkspace) {
          try {
            const granted = await api.grantWorkspace(loadedSettings.lastWorkspace);
            if (!cancelled) {
              workspaceRef.current = granted;
              setWorkspace(granted);
            }
          } catch {
            // The last workspace may have been removed or become unreadable.
          }
        }
        if (cancelled) return;

        setCompilers(foundCompilers);
        compilersRef.current = foundCompilers;
        setClangds(foundClangds);
        clangdsRef.current = foundClangds;

        let normalized: Settings = { ...loadedSettings };
        let changed = false;
        if (normalized.compilerPath && !foundCompilers.some((c) => c.path === normalized.compilerPath)) {
          normalized.compilerPath = null;
          changed = true;
        }
        if (normalized.clangdPath && !foundClangds.some((c) => c.path === normalized.clangdPath)) {
          normalized.clangdPath = null;
          changed = true;
        }
        if (changed) {
          settingsRef.current = normalized;
          setSettings(normalized);
          try {
            const saved = await api.saveSettings(normalized);
            if (!cancelled) {
              settingsRef.current = saved;
              setSettings(saved);
            }
          } catch {
            // non-fatal: next change will persist again
          }
        }
        if (cancelled) return;
        setBooted(true);
        if (foundCompilers.length === 0) {
          setSetupOpen(true);
        }
      } catch (error) {
        if (!cancelled) setBootError(errorMessage(error));
      }
    }
    void boot();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        unlisten = await listen<LspEvent>("lsp-event", (event) => {
          const payload = event.payload;
          if (payload.type === "exited") {
            if (lspStatusRef.current === "running" || lspStatusRef.current === "starting") {
              lspActiveRef.current = null;
              openedLspUrisRef.current.clear();
              clearAllLspChangeTimers();
              clearLspDiagnostics();
              setLspCompletionEnabled(false);
              updateLspStatus("error");
              setLspError(payload.message);
              showToast(payload.message, "error");
            }
            return;
          }
          if (lspStatusRef.current !== "running") return;
          const key = normalizePathKey(payload.file);
          const openDoc = docsRef.current.find(
            (doc) => doc.path && normalizePathKey(doc.path) === key,
          );
          if (openDoc && payload.version != null && payload.version !== openDoc.version) return;
          const next = { ...lspDiagnosticsRef.current };
          if (payload.diagnostics.length === 0) {
            delete next[key];
          } else {
            next[key] = {
              uri: payload.uri,
              version: payload.version ?? null,
              diagnostics: payload.diagnostics,
            };
          }
          lspDiagnosticsRef.current = next;
          setLspDiagnostics(next);
        });
      } catch {
        // events unavailable (for example when running outside Tauri)
      }
    })();
    return () => {
      unlisten?.();
    };
  }, [showToast]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        unlisten = await listen<PtyExitEvent>("pty-exit", (event) => {
          if (runIdRef.current !== event.payload.runId) return;
          setRunning(false);
          runningRef.current = false;
          const code = event.payload.exitCode;
          setRunText(code == null ? "程序已退出" : `退出码 ${code}`);
        });
      } catch {
        // ignore outside Tauri
      }
    })();
    return () => {
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        unlisten = await listen<InstallProgress>("toolchain-progress", (event) => {
          if (installTargetRef.current === "clangd") setClangdProgress(event.payload);
          else setSetupProgress(event.payload);
        });
      } catch {
        // ignore outside Tauri
      }
    })();
    return () => {
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!booted || setupOpen || settingsOpen) return;
    if (!settings.lspEnabled || !effectiveCompiler || effectiveClangd) return;
    if (clangdPromptOpen) return;
    setClangdPromptOpen(true);
  }, [booted, setupOpen, settingsOpen, settings.lspEnabled, effectiveCompiler, effectiveClangd, clangdPromptOpen]);

  useEffect(() => {
    setLspCompletionEnabled(lspStatus === "running");
  }, [lspStatus]);

  useEffect(() => {
    const task = async () => {
      while (true) {
        const target = lspDesiredRef.current;
        const current = lspActiveRef.current;
        if (!target) {
          clearAllLspChangeTimers();
          if (current) {
            await api.lspStop().catch(() => undefined);
            lspActiveRef.current = null;
            openedLspUrisRef.current.clear();
          }
          setLspCompletionEnabled(false);
          updateLspStatus("off");
          setLspError(null);
          clearLspDiagnostics();
          break;
        }
        if (current && current.key === target.key) break;
        setLspError(null);
        setLspCompletionEnabled(false);
        updateLspStatus("starting");
        clearAllLspChangeTimers();
        clearLspDiagnostics();
        lspActiveRef.current = null;
        openedLspUrisRef.current = new Set();
        await api.lspStop().catch(() => undefined);
        try {
          await api.lspStart(
            target.root,
            target.compilerPath,
            target.standard,
            target.warningProfile,
            target.clangdPath,
          );
        } catch (error) {
          if (lspDesiredRef.current?.key === target.key) {
            lspActiveRef.current = null;
            updateLspStatus("error");
            const message = `clangd 启动失败：${errorMessage(error)}`;
            setLspError(message);
            showToast(message, "error");
          }
          await api.lspStop().catch(() => undefined);
          break;
        }
        if (lspDesiredRef.current?.key !== target.key) {
          await api.lspStop().catch(() => undefined);
          lspActiveRef.current = null;
          continue;
        }
        lspActiveRef.current = target;
        updateLspStatus("running");
        break;
      }
    };
    lspQueueRef.current = lspQueueRef.current.then(task).catch((error) => {
      console.error("LSP queue failed", error);
    });
    // desired is captured through lspDesiredRef; the key and retry counter drive this effect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lspDesiredKey, lspRetryNonce]);

  useEffect(() => {
    if (lspStatus !== "running") return;
    for (const doc of docs) {
      if (!doc.path || !isCppLike(doc.path) || openedLspUrisRef.current.has(doc.uri)) continue;
      openedLspUrisRef.current.add(doc.uri);
      void api.lspOpen(doc.uri, "cpp", doc.content, doc.version).catch((error) => {
        openedLspUrisRef.current.delete(doc.uri);
        console.warn("lsp open failed", errorMessage(error));
      });
    }
  }, [docs, lspStatus]);

  useEffect(() => {
    if (!settings.autoAnalyze) {
      for (const timer of Object.values(analysisTimersRef.current)) window.clearTimeout(timer);
      analysisTimersRef.current = {};
      return;
    }
    const doc = activeDocRef.current;
    if (doc && isAnalyzableDoc(doc)) {
      const entry = analysisRef.current[doc.id];
      if (!entry || entry.docVersion !== doc.version) scheduleAnalysis(doc, 0);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings.autoAnalyze]);

  useEffect(() => {
    document.documentElement.dataset.theme = settings.theme === "light" ? "light" : "dark";
    setMonacoTheme(settings.theme);
  }, [settings.theme]);

  useEffect(() => {
    document.title = activeDoc
      ? `${isDirtyDoc(activeDoc) ? "● " : ""}${activeDoc.name} — CppEditor`
      : "CppEditor";
  }, [activeDoc]);

  useEffect(() => {
    if (!booted) return;
    clearBuildRuns();
    setBuildOutput("");
    setBuildStatus("idle");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effectiveCompiler?.path, settings.standard, settings.warningProfile]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!booted || setupOpen || settingsOpen || clangdPromptOpen) return;
      const actions = shortcutActionsRef.current;
      if (!actions) return;
      const ctrl = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      if (ctrl && !event.altKey) {
        if (key === "s") {
          event.preventDefault();
          if (event.shiftKey) actions.saveAs();
          else actions.save();
          return;
        }
        if (key === "o" && !event.shiftKey) {
          event.preventDefault();
          actions.openFile();
          return;
        }
        if (key === "n" && !event.shiftKey) {
          event.preventDefault();
          actions.newUntitled();
          return;
        }
        if (key === "w" && !event.shiftKey) {
          event.preventDefault();
          actions.closeActiveDoc();
          return;
        }
        if (key === "," && !event.shiftKey) {
          event.preventDefault();
          actions.openSettings();
          return;
        }
        if (event.key === "Enter" && !event.shiftKey) {
          event.preventDefault();
          actions.compile(true);
          return;
        }
      }
      if (event.key === "F5") {
        event.preventDefault();
        if (event.shiftKey) actions.stop();
        else actions.compile(true);
        return;
      }
      if (event.key === "F7") {
        event.preventDefault();
        actions.compile(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [booted, setupOpen, settingsOpen, clangdPromptOpen]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        const windowHandle = getCurrentWindow();
        unlisten = await windowHandle.onCloseRequested(async (event) => {
          event.preventDefault();
          if (closingWindowRef.current) return;
          closingWindowRef.current = true;
          try {
            const dirtyDocs = docsRef.current.filter(isDirtyDoc);
            if (dirtyDocs.length > 0) {
              const shouldSave = window.confirm(
                `有 ${dirtyDocs.length} 个文件尚未保存。关闭前保存全部修改吗？`,
              );
              if (shouldSave) {
                for (const doc of dirtyDocs) {
                  const saved = await saveDocumentRef.current(doc.id);
                  if (!saved) return;
                }
              } else {
                const discard = window.confirm("不保存修改并关闭窗口？");
                if (!discard) return;
              }
            }
            if (runIdRef.current) {
              await api.runStop(runIdRef.current).catch(() => undefined);
            }
            await api.lspStop().catch(() => undefined);
            await windowHandle.destroy();
          } finally {
            closingWindowRef.current = false;
          }
        });
      } catch {
        // Window close hooks are only available in the Tauri runtime.
      }
    })();
    return () => {
      unlisten?.();
    };
  }, []);

  saveDocumentRef.current = saveDocument;
  shortcutActionsRef.current = {
    save: () => void handleSave(),
    saveAs: () => void handleSaveAs(),
    openFile: () => void handleOpenFileDialog(),
    newUntitled,
    compile: (runAfter) => void handleCompile(runAfter),
    stop: () => void handleStopRun(),
    openSettings: handleOpenSettings,
    closeActiveDoc: () => void handleCloseActiveDoc(),
  };

  // -----------------------------------------------------------------------
  // Derived diagnostics, suggestions and status
  // -----------------------------------------------------------------------
  const activeAnalysisEntry = activeDoc ? analysisByDoc[activeDoc.id] : undefined;
  const activeAnalysisCurrent =
    activeDoc && activeAnalysisEntry && activeAnalysisEntry.docVersion === activeDoc.version
      ? activeAnalysisEntry
      : undefined;
  const activeAnalysis = activeAnalysisCurrent?.result;
  const activePathKey = activeDoc?.path ? normalizePathKey(activeDoc.path) : null;

  const activeBuildRun = activePathKey ? buildRuns[activePathKey] : undefined;
  const activeBuildDiagnostics =
    activeDoc && activeBuildRun && activeBuildRun.docVersion === activeDoc.version
      ? activeBuildRun.diagnostics.filter(
          (diagnostic) => normaliseFile(diagnostic.file) === activePathKey,
        )
      : [];

  const activeLspEntry = activePathKey ? lspDiagnostics[activePathKey] : undefined;
  const activeLspDiagnostics = activeLspEntry
    ? activeLspEntry.diagnostics.filter((diagnostic) =>
        activeDoc ? versionMatches(diagnostic.version ?? activeLspEntry.version, activeDoc) : true,
      )
    : [];

  const localSuggestions =
    activeDoc &&
    settings.autoAnalyze &&
    activeAnalysis &&
    isAnalyzableDoc(activeDoc) &&
    !activeAnalysis.parseError &&
    !activeAnalysis.tooLarge
      ? activeAnalysis.suggestions.filter((suggestion) => !settings.disabledRules.includes(suggestion.ruleId))
      : [];

  const cards = combineSuggestionCards(
    activeBuildDiagnostics,
    activeLspDiagnostics,
    localSuggestions,
    activeDoc ? activeDoc.version : null,
  );

  const analyzing =
    !!activeDoc &&
    settings.autoAnalyze &&
    isAnalyzableDoc(activeDoc) &&
    (!activeAnalysisCurrent || activeAnalysisEntry?.docVersion !== activeDoc.version);

  const problems: Diagnostic[] = [];
  const problemKeys = new Set<string>();
  for (const run of Object.values(buildRuns)) {
    const sourceDoc = docs.find(
      (doc) => doc.path && normalizePathKey(doc.path) === normalizePathKey(run.sourcePath),
    );
    if (!sourceDoc || sourceDoc.version !== run.docVersion) continue;
    for (const diagnostic of run.diagnostics) {
      if (diagnostic.severity !== "error" && diagnostic.severity !== "warning") continue;
      const key = problemKey(diagnostic);
      if (problemKeys.has(key)) continue;
      problemKeys.add(key);
      problems.push(diagnostic);
    }
  }
  for (const [fileKey, entry] of Object.entries(lspDiagnostics)) {
    const openDoc = docs.find((doc) => doc.path && normalizePathKey(doc.path) === fileKey);
    if (openDoc && entry.version != null && entry.version !== openDoc.version) continue;
    for (const diagnostic of entry.diagnostics) {
      if (diagnostic.severity !== "error" && diagnostic.severity !== "warning") continue;
      const key = problemKey(diagnostic);
      if (problemKeys.has(key)) continue;
      problemKeys.add(key);
      problems.push(diagnostic);
    }
  }
  problems.sort((a, b) => {
    const severityRank = { error: 0, warning: 1, info: 2, hint: 3 } as const;
    return (
      severityRank[a.severity] - severityRank[b.severity] ||
      a.file.localeCompare(b.file) ||
      a.range.start.line - b.range.start.line ||
      a.range.start.character - b.range.start.character
    );
  });
  const activeMarkers = activePathKey
    ? problems.filter((diagnostic) => normaliseFile(diagnostic.file) === activePathKey)
    : [];

  let lspTone: LspUiState["tone"] = "off";
  let lspText = "LSP 未启用";
  if (!settings.lspEnabled) {
    lspText = "LSP 未启用";
  } else if (!effectiveCompiler) {
    lspText = "LSP 等待编译器";
  } else if (!effectiveClangd) {
    lspText = "clangd 未安装";
  } else if (lspStatus === "running") {
    lspTone = "ok";
    lspText = `clangd ${effectiveClangd.version} · LSP 就绪`;
  } else if (lspStatus === "starting") {
    lspTone = "busy";
    lspText = "clangd 启动中…";
  } else if (lspStatus === "error") {
    lspTone = "error";
    lspText = "LSP 已停止 · 重试";
  } else {
    lspText = `clangd ${effectiveClangd.version} · 打开 C++ 文件后启用`;
  }

  const runLabel = running ? "运行中" : runText;
  const errorCount = problems.filter((diagnostic) => diagnostic.severity === "error").length;
  const warningCount = problems.filter((diagnostic) => diagnostic.severity === "warning").length;

  function toggleActivity(view: SideView) {
    if (sidebarVisible && sideView === view) {
      setSidebarVisible(false);
      return;
    }
    setSideView(view);
    setSidebarVisible(true);
  }

  // -----------------------------------------------------------------------
  // Render
  // -----------------------------------------------------------------------
  if (bootError) {
    return (
      <div className="boot-screen">
        <CircleAlert size={36} />
        <h1>启动失败</h1>
        <pre>{bootError}</pre>
        <button className="button primary" onClick={() => window.location.reload()}>
          重新加载
        </button>
      </div>
    );
  }

  if (!booted) {
    return (
      <div className="boot-screen">
        <Loader2 size={32} className="spin" />
        <h1>CppEditor</h1>
        <p className="muted">正在探测编译器和语言服务…</p>
      </div>
    );
  }

  return (
    <div className={`app theme-${settings.theme}`}>
      <header className="toolbar">
        <div className="brand">
          <span className="brand-mark">&lt;+&gt;</span>
          <span className="brand-name">CppEditor</span>
        </div>
        <div className="toolbar-group">
          <button className="toolbar-button" onClick={() => void handleOpenFolder()} title="打开文件夹">
            <FolderOpen size={16} />
            <span>打开文件夹</span>
          </button>
          <button className="toolbar-button" onClick={() => void handleOpenFileDialog()} title="打开文件 (Ctrl+O)">
            <FileCode2 size={16} />
            <span>打开</span>
          </button>
          <button className="toolbar-button" onClick={newUntitled} title="新建未命名文件 (Ctrl+N)">
            <Plus size={16} />
            <span>新建</span>
          </button>
          <button
            className="toolbar-button"
            onClick={() => void handleSave()}
            disabled={!activeDoc}
            title="保存 (Ctrl+S)"
          >
            <Save size={16} />
            <span>保存</span>
          </button>
          <button
            className="toolbar-button"
            onClick={() => void handleSaveAs()}
            disabled={!activeDoc}
            title="另存为 (Ctrl+Shift+S)"
          >
            <FilePenLine size={16} />
            <span>另存为</span>
          </button>
        </div>
        <div className="toolbar-spacer" />
        <div className="workspace-label" title={workspace?.root ?? ""}>
          {workspace ? basename(workspace.root) : "未打开工作区"}
        </div>
        <div className="toolbar-group">
          <button
            className="toolbar-button"
            onClick={() => void handleCompile(false)}
            disabled={compiling || running || !activeDoc}
            title="仅编译 (F7)"
          >
            <Hammer size={16} />
            <span>编译</span>
          </button>
          <button
            className="toolbar-button primary"
            onClick={() => void handleCompile(true)}
            disabled={compiling || running || !activeDoc}
            title="编译并运行 (F5 / Ctrl+Enter)"
          >
            <Play size={15} />
            <span>运行</span>
          </button>
          <button
            className="toolbar-button danger"
            onClick={() => void handleStopRun()}
            disabled={!running}
            title="停止程序 (Shift+F5)"
          >
            <Square size={14} />
            <span>停止</span>
          </button>
          <button
            className="toolbar-button icon-only"
            onClick={() => setBottomVisible((value) => !value)}
            title="显示/收起底部面板"
            aria-label="显示或收起底部面板"
          >
            <PanelBottom size={16} />
          </button>
          <button className="toolbar-button icon-only" onClick={handleOpenSettings} title="设置" aria-label="设置">
            <SettingsIcon size={16} />
          </button>
        </div>
      </header>

      <div className="workbench">
        <aside className="activitybar" aria-label="活动栏">
          <button
            className={`activity-button ${sidebarVisible && sideView === "explorer" ? "active" : ""}`}
            onClick={() => {
              setSideView("explorer");
              setSidebarVisible(true);
            }}
            title="资源管理器"
          >
            <Files size={22} />
          </button>
          <button
            className={`activity-button ${sidebarVisible && sideView === "suggestions" ? "active" : ""}`}
            onClick={() => {
              setSideView("suggestions");
              setSidebarVisible(true);
            }}
            title="建议"
          >
            <Sparkles size={22} />
            {cards.length > 0 ? <span className="activity-badge">{cards.length > 99 ? "99+" : cards.length}</span> : null}
          </button>
          <div className="activity-spacer" />
          <button className="activity-button" onClick={handleOpenSettings} title="设置">
            <SettingsIcon size={21} />
          </button>
        </aside>

        {sidebarVisible ? (
          <aside className="sidebar">
            {sideView === "explorer" ? (
              <Explorer
                workspace={workspace}
                activePath={activeDoc?.path ?? null}
                onOpenFolder={() => void handleOpenFolder()}
                onOpenFileDialog={() => void handleOpenFileDialog()}
                onNewUntitled={newUntitled}
                onOpenFile={(path) => void openPath(path, false)}
                onRefresh={refreshWorkspaceEntries}
                onToast={showToast}
              />
            ) : (
              <SuggestionsPanel
                cards={cards}
                parseError={!!activeAnalysis?.parseError}
                tooLarge={!!activeAnalysis?.tooLarge}
                analyzing={analyzing}
                onApply={applySuggestion}
                onCopy={(card) => void copySuggestion(card)}
                onJump={jumpToSuggestion}
              />
            )}
          </aside>
        ) : null}

        <main className="editor-column">
          <div className="editor-region">
            <EditorPane
              docs={docs}
              activeDoc={activeDoc}
              markers={activeMarkers}
              gutterSuggestions={cards}
              theme={settings.theme}
              fontSize={settings.fontSize}
              revealRequest={revealRequest}
              onActivate={activateDoc}
              onClose={(id) => void closeDoc(id)}
              onChange={handleContentChange}
              onCursor={setCursor}
              onEditorReady={(editor) => {
                editorRef.current = editor;
                if (!editor) setCursor(null);
              }}
              onOpenFolder={() => void handleOpenFolder()}
              onOpenFile={() => void handleOpenFileDialog()}
              onNewUntitled={newUntitled}
            />
          </div>
          <BottomPanel
            visible={bottomVisible && docs.length > 0}
            activeTab={bottomTab}
            onTabChange={setBottomTab}
            onClose={() => setBottomVisible(false)}
            problems={problems}
            buildOutput={buildOutput}
            buildStatus={buildStatus}
            runId={runId}
            running={running}
            theme={settings.theme}
            onOpenDiagnostic={openDiagnostic}
          />
        </main>
      </div>

      <StatusBar
        compiler={effectiveCompiler}
        standard={settings.standard}
        lspText={lspText}
        lspTone={lspTone}
        cursor={cursor}
        runText={runLabel}
        runActive={running}
        onCompilerClick={handleCompilerClick}
        onLspClick={handleLspClick}
        onStandardClick={handleOpenSettings}
      />

      {setupOpen && platform ? (
        <SetupModal
          platform={platform}
          noCompiler={compilers.length === 0}
          busy={setupBusy}
          busyMode={setupBusyMode}
          progress={setupProgress}
          error={setupError}
          onClose={() => {
            if (setupBusy) return;
            setSetupOpen(false);
            setSetupError(null);
          }}
          onInstall={(mode) => void handleInstallCompiler(mode)}
          onCancel={handleCancelInstall}
          onPickDirectory={() => void handlePickCompilerDirectory()}
        />
      ) : null}

      {clangdPromptOpen && platform ? (
        <ClangdPrompt
          platform={platform}
          busy={clangdBusy}
          progress={clangdProgress}
          error={clangdError}
          onDownload={() => void handleInstallClangd()}
          onPick={() => void handlePickClangd(true)}
          onSkip={() => void handleSkipClangd()}
          onCancel={handleCancelInstall}
        />
      ) : null}

      {settingsOpen && platform ? (
        <SettingsModal
          settings={settings}
          compilers={compilers}
          clangds={clangds}
          platform={platform}
          lspStatus={lspStatus}
          lspError={lspError}
          clangdBusy={clangdBusy}
          clangdProgress={clangdProgress}
          clangdError={clangdError}
          onClose={() => setSettingsOpen(false)}
          onChangeSettings={(patch) => void updateSettings(patch)}
          onSelectCompiler={(path) => void updateSettings({ compilerPath: path })}
          onSelectClangd={(path) => void updateSettings({ clangdPath: path })}
          onOpenSetup={handleOpenSetupFromSettings}
          onInstallClangd={() => void handleInstallClangd()}
          onPickClangd={() => void handlePickClangd(false)}
          onRetryLsp={retryLsp}
        />
      ) : null}

      <div className="toast-container" aria-live="polite">
        {toasts.map((toast) => (
          <div key={toast.id} className={`toast toast-${toast.kind}`}>
            <span>{toast.message}</span>
            <button
              className="toast-close"
              onClick={() => setToasts((previous) => previous.filter((item) => item.id !== toast.id))}
              aria-label="关闭通知"
            >
              <X size={14} />
            </button>
          </div>
        ))}
      </div>
    </div>
  );
}

function normaliseFile(file: string): string {
  return normalizePathKey(file);
}

function problemKey(diagnostic: Diagnostic): string {
  // GCC and clangd describe the same problem at the same start position but
  // often with different end columns and error codes. The Problems panel shows
  // a single row per source location + severity; the compiler row is preferred
  // because build diagnostics are collected first.
  return `${normaliseFile(diagnostic.file)}:${diagnostic.range.start.line}:${diagnostic.range.start.character}:${diagnostic.severity}`;
}
