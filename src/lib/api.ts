import { invoke } from "@tauri-apps/api/core";
import type {
  AnalysisResult,
  BuildResult,
  ClangdInfo,
  CompilerInfo,
  CompletionResultDto,
  FileEntry,
  FileReadResult,
  FileWriteResult,
  PlatformInfo,
  RunStarted,
  Settings,
  WorkspaceInfo,
} from "./types";

export const getSettings = () => invoke<Settings>("get_settings");
export const saveSettings = (settings: Settings) => invoke<Settings>("save_settings", { settings });
export const getPlatformInfo = () => invoke<PlatformInfo>("get_platform_info");

export const detectCompilers = () => invoke<CompilerInfo[]>("detect_compilers");
export const validateCompiler = (path: string) => invoke<CompilerInfo>("validate_compiler", { path });
export const loadToolchainDir = (path: string) => invoke<CompilerInfo[]>("load_toolchain_dir", { path });
export const installToolchain = (mode: "local" | "system") => invoke<CompilerInfo>("install_toolchain", { mode });
export const cancelInstall = () => invoke<void>("cancel_install");

export const detectClangd = () => invoke<ClangdInfo[]>("detect_clangd");
export const validateClangd = (path: string) => invoke<ClangdInfo>("validate_clangd", { path });
export const installClangd = () => invoke<ClangdInfo>("install_clangd");

export const grantWorkspace = (path: string) => invoke<WorkspaceInfo>("grant_workspace", { path });
export const grantFile = (path: string) => invoke<void>("grant_file", { path });
export const listDir = (path: string) => invoke<FileEntry[]>("list_dir", { path });
export const readFile = (path: string) => invoke<FileReadResult>("read_file", { path });
export const writeFile = (path: string, content: string, eol: string, bom: boolean, expectedMtimeMs: number | null) =>
  invoke<FileWriteResult>("write_file", { path, content, eol, bom, expectedMtimeMs });
export const createPath = (path: string, isDir: boolean) => invoke<void>("create_path", { path, isDir });
export const renamePath = (from: string, to: string) => invoke<void>("rename_path", { from, to });
export const deletePath = (path: string, recursive: boolean) => invoke<void>("delete_path", { path, recursive });

export const analyzeSource = (path: string | null, text: string, docVersion: number) =>
  invoke<AnalysisResult>("analyze_source", { path, text, docVersion });

export const lspStart = (workspaceRoot: string, compilerPath: string, standard: string, warningProfile: string, clangdPath: string) =>
  invoke<void>("lsp_start", { workspaceRoot, compilerPath, standard, warningProfile, clangdPath });
export const lspStop = () => invoke<void>("lsp_stop");
export const lspOpen = (uri: string, languageId: string, text: string, version: number) =>
  invoke<void>("lsp_open", { uri, languageId, text, version });
export const lspChange = (uri: string, text: string, version: number) => invoke<void>("lsp_change", { uri, text, version });
export const lspClose = (uri: string) => invoke<void>("lsp_close", { uri });
export const lspComplete = (uri: string, line: number, character: number) =>
  invoke<CompletionResultDto>("lsp_complete", { uri, line, character });

export const buildFile = (path: string, compilerPath: string, standard: string, warningProfile: string) =>
  invoke<BuildResult>("build_file", { path, compilerPath, standard, warningProfile });

export const runProgram = (program: string, cwd: string, compilerPath: string | null, runId: string) =>
  invoke<RunStarted>("run_program", { program, cwd, compilerPath, runId });
export const runWrite = (runId: string, data: string) => invoke<void>("run_write", { runId, data });
export const runResize = (runId: string, rows: number, cols: number) => invoke<void>("run_resize", { runId, rows, cols });
export const runStop = (runId: string) => invoke<void>("run_stop", { runId });
