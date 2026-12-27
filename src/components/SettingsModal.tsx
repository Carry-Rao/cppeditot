import { BookOpen, Cpu, Download, FileSearch, Loader2, Radio, RefreshCw, Settings2 } from "lucide-react";

import {
  RULE_DEFINITIONS,
  SOURCE_LABELS,
  formatBytes,
  formatSource,
} from "../lib/format";
import type {
  ClangdInfo,
  CompilerInfo,
  InstallProgress,
  PlatformInfo,
  Settings,
  WarningCategory,
} from "../lib/types";
import { Modal } from "./Modal";

interface SettingsModalProps {
  settings: Settings;
  compilers: CompilerInfo[];
  clangds: ClangdInfo[];
  platform: PlatformInfo;
  lspStatus: string;
  lspError: string | null;
  clangdBusy: boolean;
  clangdProgress: InstallProgress | null;
  clangdError: string | null;
  onClose: () => void;
  onChangeSettings: (patch: Partial<Settings>) => void;
  onSelectCompiler: (path: string | null) => void;
  onSelectClangd: (path: string | null) => void;
  onOpenSetup: () => void;
  onInstallClangd: () => void;
  onPickClangd: () => void;
  onRetryLsp: () => void;
}

function lspStatusText(status: string): string {
  switch (status) {
    case "running":
      return "已启动";
    case "starting":
      return "启动中…";
    case "error":
      return "已停止";
    case "off":
      return "未启用";
    default:
      return status;
  }
}

export function SettingsModal({
  settings,
  compilers,
  clangds,
  platform,
  lspStatus,
  lspError,
  clangdBusy,
  clangdProgress,
  clangdError,
  onClose,
  onChangeSettings,
  onSelectCompiler,
  onSelectClangd,
  onOpenSetup,
  onInstallClangd,
  onPickClangd,
  onRetryLsp,
}: SettingsModalProps) {
  const selectedCompiler = settings.compilerPath;
  const selectedClangd = settings.clangdPath;
  const percent =
    clangdProgress?.downloaded != null && clangdProgress?.total
      ? Math.min(100, Math.round((clangdProgress.downloaded / clangdProgress.total) * 100))
      : null;

  function toggleRule(ruleId: string, enabled: boolean) {
    const disabled = enabled
      ? settings.disabledRules.filter((id) => id !== ruleId)
      : Array.from(new Set([...settings.disabledRules, ruleId]));
    onChangeSettings({ disabledRules: disabled });
  }

  return (
    <Modal title="设置" size="large" onClose={onClose}>
      <div className="settings-content">
        <section className="settings-section">
          <div className="settings-heading">
            <Cpu size={17} />
            <h3>编译器</h3>
          </div>
          <p className="settings-hint">
            启动时会先探测可用的 g++/clang++。已找到时直接使用，不会自动下载；这里可以切换或安装其他工具链。
          </p>
          <label className={`radio-row ${selectedCompiler == null ? "selected" : ""}`}>
            <input type="radio" checked={selectedCompiler == null} onChange={() => onSelectCompiler(null)} />
            <span className="radio-label">
              <strong>自动（系统优先）</strong>
              <span className="muted">系统 g++ 优先，其次系统 clang++，再其次已有的本地安装</span>
            </span>
          </label>
          {compilers.map((compiler) => (
            <label
              key={compiler.path}
              className={`radio-row ${selectedCompiler === compiler.path ? "selected" : ""}`}
            >
              <input type="radio" checked={selectedCompiler === compiler.path} onChange={() => onSelectCompiler(compiler.path)} />
              <span className="radio-label">
                <strong>
                  {compiler.label}
                  <span className={`source-pill source-${compiler.source}`}>{formatSource(compiler.source)}</span>
                </strong>
                <span className="path-text">{compiler.path}</span>
              </span>
            </label>
          ))}
          {compilers.length === 0 ? <div className="callout warn">还没有发现可用的 g++/clang++。</div> : null}
          <button className="button" onClick={onOpenSetup}>
            安装 GCC 16 / 加载指定目录…
          </button>
        </section>

        <section className="settings-section">
          <div className="settings-heading">
            <Radio size={17} />
            <h3>clangd 语言服务</h3>
          </div>
          <label className="toggle-row">
            <input
              type="checkbox"
              checked={settings.lspEnabled}
              onChange={(event) => onChangeSettings({ lspEnabled: event.target.checked })}
            />
            <span>
              启用 clangd（实时诊断与 Tab 补全）
              <span className={`lsp-status lsp-${lspStatus}`}> · {lspStatusText(lspStatus)}</span>
            </span>
          </label>
          {lspError ? <div className="callout error">{lspError}</div> : null}
          <label className={`radio-row ${selectedClangd == null ? "selected" : ""}`}>
            <input type="radio" checked={selectedClangd == null} onChange={() => onSelectClangd(null)} />
            <span className="radio-label">
              <strong>自动选择（最高版本）</strong>
            </span>
          </label>
          {clangds.map((clangd) => (
            <label key={clangd.path} className={`radio-row ${selectedClangd === clangd.path ? "selected" : ""}`}>
              <input type="radio" checked={selectedClangd === clangd.path} onChange={() => onSelectClangd(clangd.path)} />
              <span className="radio-label">
                <strong>
                  clangd {clangd.version}
                  <span className={`source-pill source-${clangd.source}`}>{formatSource(clangd.source)}</span>
                </strong>
                <span className="path-text">{clangd.path}</span>
              </span>
            </label>
          ))}
          {clangds.length === 0 ? (
            <div className="callout warn">
              没有找到 clangd。{platform.clangdDownloadSupported ? "可以下载官方固定版本，或选择已有的可执行文件。" : "当前平台没有可下载的 clangd，请选择已有 clangd。"}
            </div>
          ) : null}
          <div className="button-row">
            <button
              className="button"
              disabled={clangdBusy || !platform.clangdDownloadSupported}
              onClick={onInstallClangd}
              title={platform.clangdDownloadSupported ? "下载固定版本的 clangd 到应用数据目录" : "当前平台没有官方独立 clangd 下载包"}
            >
              {clangdBusy ? <Loader2 size={15} className="spin" /> : <Download size={15} />} 下载 clangd
            </button>
            <button className="button" disabled={clangdBusy} onClick={onPickClangd}>
              <FileSearch size={15} /> 选择已有 clangd…
            </button>
            {lspStatus === "error" ? (
              <button className="button" onClick={onRetryLsp}>
                <RefreshCw size={15} /> 重试启动 LSP
              </button>
            ) : null}
          </div>
          {clangdBusy ? (
            <div className="install-progress">
              <div className="install-progress-head">
                <Loader2 size={15} className="spin" />
                <span>{clangdProgress?.message ?? "正在下载 clangd…"}</span>
                {percent != null ? <span className="install-percent">{percent}%</span> : null}
              </div>
              {percent != null ? (
                <div className="progress-track">
                  <div className="progress-fill" style={{ width: `${percent}%` }} />
                </div>
              ) : null}
              {clangdProgress?.downloaded != null && clangdProgress?.total ? (
                <div className="install-bytes">
                  {formatBytes(clangdProgress.downloaded)} / {formatBytes(clangdProgress.total)}
                </div>
              ) : null}
            </div>
          ) : null}
          {clangdError ? <div className="callout error">{clangdError}</div> : null}
          <p className="settings-hint">
            clangd 只用于实时诊断和补全，真正生成可执行文件的仍然是所选 GCC/Clang。没有 clangd 时会退回 Monaco 词级补全和编译诊断。
          </p>
        </section>

        <section className="settings-section">
          <div className="settings-heading">
            <Settings2 size={17} />
            <h3>构建与编辑器</h3>
          </div>
          <div className="form-grid">
            <label>
              C++ 标准
              <select value={settings.standard} onChange={(event) => onChangeSettings({ standard: event.target.value })}>
                <option value="c++17">C++17</option>
                <option value="c++20">C++20</option>
                <option value="c++23">C++23</option>
                <option value="c++26">C++26</option>
              </select>
            </label>
            <label>
              警告配置
              <select
                value={settings.warningProfile}
                onChange={(event) => onChangeSettings({ warningProfile: event.target.value })}
              >
                <option value="standard">标准（-Wall -Wextra）</option>
                <option value="strict">严格（追加 shadow/conversion/pedantic）</option>
              </select>
            </label>
            <label>
              主题
              <select value={settings.theme} onChange={(event) => onChangeSettings({ theme: event.target.value })}>
                <option value="dark">深色</option>
                <option value="light">浅色</option>
              </select>
            </label>
            <label>
              编辑器字号
              <input
                type="number"
                min={9}
                max={32}
                value={settings.fontSize}
                onChange={(event) => {
                  const value = Number(event.target.value);
                  if (Number.isFinite(value)) onChangeSettings({ fontSize: Math.max(9, Math.min(32, value)) });
                }}
              />
            </label>
          </div>
          <label className="toggle-row">
            <input
              type="checkbox"
              checked={settings.autoAnalyze}
              onChange={(event) => onChangeSettings({ autoAnalyze: event.target.checked })}
            />
            <span>自动分析当前文件的简化建议（关闭后仍显示编译器/LSP 警告）</span>
          </label>
        </section>

        <section className="settings-section">
          <div className="settings-heading">
            <Settings2 size={17} />
            <h3>本地规则</h3>
          </div>
          <p className="settings-hint">
            规则只决定是否显示对应的本地建议；所有编译器和 clangd 的 warning 仍会按“更简洁 / 安全 / 性能 / 宏 / 其他警告”出现在建议面板。
          </p>
          <div className="rule-grid">
            {RULE_DEFINITIONS.map((rule) => {
              const enabled = !settings.disabledRules.includes(rule.id);
              return (
                <label key={rule.id} className="rule-toggle" title={rule.description}>
                  <input type="checkbox" checked={enabled} onChange={(event) => toggleRule(rule.id, event.target.checked)} />
                  <span>
                    <strong>
                      {rule.id} · {rule.title}
                    </strong>
                    <small>{rule.description}</small>
                  </span>
                </label>
              );
            })}
          </div>
        </section>

        <section className="settings-section">
          <div className="settings-heading">
            <BookOpen size={17} />
            <h3>关于与隐私</h3>
          </div>
          <p className="settings-hint">
            编译和简化分析在本机进行；clangd 也不上传代码。只有在你确认安装 GCC 16 或 clangd 时才会访问网络并获得校验过的工具。
          </p>
          <p className="settings-hint">
            内置清单来源：Windows 使用 WinLibs MinGW-w64 GCC 16.2.0；Linux 通过 conda-forge 的 GCC 16.2.0 包；clangd 使用官方 23.1.0 发行包。工具链和详细的第三方许可证保存在各自安装目录及项目 README 中。
          </p>
          <p className="settings-hint">
            编辑器与终端内置 Maple Mono CN（Regular / Bold 转为 WOFF2），版权归 The Maple Mono Project Authors，按 SIL OFL 1.1 授权。许可证随应用附带：licenses/MapleMono-OFL.txt。
          </p>
        </section>
      </div>
    </Modal>
  );
}
