import { Download, FileSearch, Loader2, Radio, XCircle } from "lucide-react";

import type { InstallProgress, PlatformInfo } from "../lib/types";
import { formatBytes } from "../lib/format";
import { Modal } from "./Modal";

interface ClangdPromptProps {
  platform: PlatformInfo;
  busy: boolean;
  progress: InstallProgress | null;
  error: string | null;
  onDownload: () => void;
  onPick: () => void;
  onSkip: () => void;
  onCancel: () => void;
}

export function ClangdPrompt({ platform, busy, progress, error, onDownload, onPick, onSkip, onCancel }: ClangdPromptProps) {
  const percent =
    progress?.downloaded != null && progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  return (
    <Modal title="启用 clangd 语言服务" size="small" onClose={busy ? undefined : onSkip} dismissable={!busy}>
      <div className="clangd-prompt">
        <div className="clangd-icon">
          <Radio size={28} />
        </div>
        <p>
          clangd 让编辑器在保存和编译之前就实时标出语法、类型错误和警告，并为 <strong>Tab 补全</strong> 提供函数参数、重载和文档。
          它只做分析，不替代编译。
        </p>
        <p className="muted">
          没有 clangd 时仍可编辑和编译，但只有编译后才看得到编译错误，补全退回 Monaco 的词级补全。
        </p>
        {busy ? (
          <div className="install-progress">
            <div className="install-progress-head">
              <Loader2 size={15} className="spin" />
              <span>{progress?.message ?? "正在准备下载 clangd…"}</span>
              {percent != null ? <span className="install-percent">{percent}%</span> : null}
            </div>
            {percent != null ? (
              <div className="progress-track">
                <div className="progress-fill" style={{ width: `${percent}%` }} />
              </div>
            ) : null}
            {progress?.downloaded != null && progress?.total ? (
              <div className="install-bytes">
                {formatBytes(progress.downloaded)} / {formatBytes(progress.total)}
              </div>
            ) : null}
            <button className="link-button" onClick={onCancel}>
              取消下载
            </button>
          </div>
        ) : (
          <div className="clangd-actions">
            <button className="button primary" disabled={!platform.clangdDownloadSupported} onClick={onDownload}>
              <Download size={15} /> 下载 clangd
            </button>
            <button className="button" onClick={onPick}>
              <FileSearch size={15} /> 选择已有 clangd
            </button>
            <button className="link-button" onClick={onSkip}>
              暂不启用
            </button>
          </div>
        )}
        {!platform.clangdDownloadSupported && !busy ? (
          <p className="option-warning">当前平台没有可下载的官方 clangd 包；可以选择已有 clangd，或暂不启用。</p>
        ) : null}
        {error ? (
          <div className="callout error">
            <XCircle size={16} />
            <span>{error}</span>
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
