import { FolderInput, HardDriveDownload, Loader2, ShieldCheck, XCircle } from "lucide-react";

import type { InstallProgress, PlatformInfo } from "../lib/types";
import { formatBytes } from "../lib/format";
import { Modal } from "./Modal";

export type GccInstallMode = "local" | "system" | null;

interface SetupModalProps {
  platform: PlatformInfo;
  noCompiler: boolean;
  busy: boolean;
  busyMode: GccInstallMode;
  progress: InstallProgress | null;
  error: string | null;
  onClose: () => void;
  onInstall: (mode: "local" | "system") => void;
  onCancel: () => void;
  onPickDirectory: () => void;
}

export function SetupModal({
  platform,
  noCompiler,
  busy,
  busyMode,
  progress,
  error,
  onClose,
  onInstall,
  onCancel,
  onPickDirectory,
}: SetupModalProps) {
  const percent =
    progress?.downloaded != null && progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  const systemDisabled = busy || !platform.gccSystemSupported;
  const localDisabled = busy || !platform.gccLocalSupported;

  return (
    <Modal
      title="获取 C++ 编译器"
      size="medium"
      onClose={busy ? undefined : onClose}
      dismissable={!busy}
    >
      <div className="setup-content">
        <p className="setup-lead">
          {noCompiler
            ? "没有找到可用的 g++ 或 clang++。请选择一种获取方式；应用不会擅自替你决定。"
            : "可以在这里安装或加载其他 GCC 16 工具链。已有可用编译器时，应用默认仍直接使用它，不会自动安装。"}
        </p>

        {platform.note ? <div className="callout info">{platform.note}</div> : null}

        <div className="setup-options">
          <section className={`setup-option ${systemDisabled ? "disabled" : ""}`}>
            <div className="setup-option-icon">
              <ShieldCheck size={22} />
            </div>
            <div className="setup-option-body">
              <h3>系统安装</h3>
              <p>把 GCC 16.2.0 安装到所有用户可访问的系统目录，适合希望整个电脑都能使用它的场景。</p>
              <p className="option-note">
                需要管理员授权（Windows UAC / Linux pkexec）。不修改 PATH；路径：
                <code>{platform.systemToolchainsDir ?? "—"}</code>
              </p>
              {!platform.gccSystemSupported ? (
                <p className="option-warning">{platform.os === "macos" ? "macOS 上请先安装 Apple Command Line Tools（提供 clang++）；本应用不在这里系统安装 GCC。" : "当前平台/架构没有可用的 GCC 16 安装包。"}</p>
              ) : null}
              <button className="button primary" disabled={systemDisabled} onClick={() => onInstall("system")}>
                系统安装
              </button>
            </div>
          </section>

          <section className={`setup-option ${localDisabled ? "disabled" : ""}`}>
            <div className="setup-option-icon">
              <HardDriveDownload size={22} />
            </div>
            <div className="setup-option-body">
              <h3>本地安装</h3>
              <p>把 GCC 16.2.0 安装到当前用户的应用数据目录，无需管理员权限，仅供本应用使用。</p>
              <p className="option-note">路径：<code>{platform.localToolchainsDir ?? "—"}</code></p>
              {!platform.gccLocalSupported ? (
                <p className="option-warning">{platform.os === "macos" ? "macOS 上不存在可独立工作的本地 GCC 包（它仍依赖 Apple SDK），请使用已有 clang++ 或加载目录。" : "当前平台/架构暂无预编译 GCC 16 包。"}</p>
              ) : null}
              <button className="button primary" disabled={localDisabled} onClick={() => onInstall("local")}>
                本地安装
              </button>
            </div>
          </section>

          <section className={`setup-option ${busy ? "disabled" : ""}`}>
            <div className="setup-option-icon">
              <FolderInput size={22} />
            </div>
            <div className="setup-option-body">
              <h3>加载指定目录</h3>
              <p>如果你已经有解压好的 MinGW-w64、LLVM、MSYS2 或其他 C++ 工具链，直接选择它的目录即可。</p>
              <p className="option-note">不会复制或修改该目录；下次启动会重新验证编译器是否仍然可用。找不到时会回到这个选择。</p>
              <button className="button" disabled={busy} onClick={onPickDirectory}>
                选择目录…
              </button>
            </div>
          </section>
        </div>

        {busy || progress ? (
          <div className="install-progress" role="status" aria-live="polite">
            <div className="install-progress-head">
              {busy ? <Loader2 size={15} className="spin" /> : null}
              <span>{progress?.message ?? (busyMode === "system" ? "正在请求管理员授权…" : "正在准备安装…")}</span>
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
            {busyMode === "local" && busy ? (
              <button className="link-button" onClick={onCancel}>
                取消下载/安装
              </button>
            ) : null}
            {busyMode === "system" && busy ? (
              <div className="option-note">管理员授权和写入系统目录期间不能取消；请在弹出的系统对话框中确认或拒绝。</div>
            ) : null}
          </div>
        ) : null}

        {error ? (
          <div className="callout error">
            <XCircle size={16} />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="setup-footer">
          <span className="muted">下载的资产都会按固定清单校验 SHA-256，验证失败会丢弃。</span>
          <button className="button" disabled={busy} onClick={onClose}>
            稍后再说
          </button>
        </div>
      </div>
    </Modal>
  );
}
