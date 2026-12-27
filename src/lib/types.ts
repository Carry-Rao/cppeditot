export type CompilerFamily = "gcc" | "clang";
export type CompilerSource = "system" | "local" | "systemManaged" | "loaded";
export type WarningCategory = "simplify" | "safety" | "performance" | "macro" | "other";
export type DiagnosticSeverity = "error" | "warning" | "info" | "hint";

export interface CompilerInfo {
  id: string;
  path: string;
  name: string;
  family: CompilerFamily;
  version: string;
  versionTuple: [number, number, number];
  source: CompilerSource;
  label: string;
}

export interface ClangdInfo {
  id: string;
  path: string;
  version: string;
  versionMajor: number;
  source: CompilerSource;
  bundled: boolean;
}

export interface Settings {
  compilerPath: string | null;
  standard: string;
  warningProfile: string;
  theme: string;
  fontSize: number;
  autoAnalyze: boolean;
  disabledRules: string[];
  clangdPath: string | null;
  lspEnabled: boolean;
  lastWorkspace: string | null;
  loadedCompilers: string[];
}

export interface PlatformInfo {
  os: string;
  arch: string;
  gccLocalSupported: boolean;
  gccSystemSupported: boolean;
  clangdDownloadSupported: boolean;
  systemToolchainsDir: string | null;
  localToolchainsDir: string | null;
  note: string | null;
}

export interface FileEntry {
  name: string;
  path: string;
  isDir: boolean;
}

export interface WorkspaceInfo {
  root: string;
  entries: FileEntry[];
}

export interface FileReadResult {
  path: string;
  content: string;
  eol: string;
  bom: boolean;
  mtimeMs: number;
}

export interface FileWriteResult {
  path: string;
  mtimeMs: number;
}

export interface TextPosition {
  line: number;
  character: number;
}

export interface TextRange {
  start: TextPosition;
  end: TextPosition;
}

export interface Diagnostic {
  file: string;
  range: TextRange;
  severity: DiagnosticSeverity;
  source: string;
  code?: string | null;
  message: string;
  category?: WarningCategory | null;
  explanation?: string | null;
  version?: number | null;
}

export interface SuggestionEdit {
  range: TextRange;
  newText: string;
}

export interface SuggestionDto {
  id: string;
  ruleId: string;
  title: string;
  message: string;
  explanation: string;
  category: WarningCategory;
  source: string;
  range: TextRange;
  edit?: SuggestionEdit | null;
  autoApplicable: boolean;
  docVersion: number;
}

export interface AnalysisResult {
  suggestions: SuggestionDto[];
  parseError: boolean;
  tooLarge: boolean;
}

export interface CompletionItemDto {
  label: string;
  kind?: number | null;
  detail?: string | null;
  documentation?: string | null;
  sortText?: string | null;
  filterText?: string | null;
  insertText?: string | null;
  insertTextFormat?: number | null;
  textEdit?: SuggestionEdit | null;
  deprecated: boolean;
  preselect: boolean;
}

export interface CompletionResultDto {
  items: CompletionItemDto[];
  incomplete: boolean;
}

export interface BuildResult {
  success: boolean;
  exitCode?: number | null;
  output: string;
  diagnostics: Diagnostic[];
  binary?: string | null;
  durationMs: number;
  command: string[];
}

export interface InstallProgress {
  stage: string;
  message: string;
  downloaded?: number | null;
  total?: number | null;
}

export type LspEvent =
  | {
      type: "diagnostics";
      uri: string;
      file: string;
      version?: number | null;
      diagnostics: Diagnostic[];
    }
  | { type: "exited"; message: string };

export interface RunStarted {
  runId: string;
}

export interface PtyDataEvent {
  runId: string;
  data: string;
}

export interface PtyExitEvent {
  runId: string;
  exitCode?: number | null;
}

export interface OpenDocument {
  id: string;
  path: string | null;
  uri: string;
  name: string;
  content: string;
  savedContent: string;
  eol: string;
  bom: boolean;
  mtimeMs: number | null;
  version: number;
  language: string;
}

export interface AnalysisEntry {
  docVersion: number;
  result: AnalysisResult;
}

export interface BuildRun {
  sourcePath: string;
  docVersion: number;
  diagnostics: Diagnostic[];
  success: boolean;
}

export type BottomTab = "problems" | "output" | "run";
export type SideView = "explorer" | "suggestions";
