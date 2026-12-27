import { Cpu, Radio, TerminalSquare } from "lucide-react";

import type { CompilerInfo } from "../lib/types";
import { formatSource } from "../lib/format";

interface StatusBarProps {
  compiler: CompilerInfo | null;
  standard: string;
  lspText: string;
  lspTone: "ok" | "busy" | "error" | "off";
  cursor: { line: number; column: number } | null;
  runText: string;
  runActive: boolean;
  onCompilerClick: () => void;
  onLspClick: () => void;
  onStandardClick: () => void;
}

export function StatusBar({
  compiler,
  standard,
  lspText,
  lspTone,
  cursor,
  runText,
  runActive,
  onCompilerClick,
  onLspClick,
  onStandardClick,
}: StatusBarProps) {
  return (
    <footer className="statusbar">
      <button
        className={`status-item ${compiler ? "" : "status-warn"}`}
        onClick={onCompilerClick}
        title={compiler ? compiler.path : "点击选择或安装编译器"}
      >
        <Cpu size={13} />
        <span>
          {compiler ? `${compiler.label} · ${formatSource(compiler.source)}` : "未配置编译器"}
        </span>
      </button>
      <button className="status-item" onClick={onStandardClick} title="点击打开标准设置">
        <span>{standard.replace("c++", "C++")}</span>
      </button>
      <button className={`status-item lsp-${lspTone}`} onClick={onLspClick} title="点击管理 clangd 语言服务">
        <Radio size={13} />
        <span className={`status-dot dot-${lspTone}`} />
        <span>{lspText}</span>
      </button>
      <div className="status-spacer" />
      {runActive ? (
        <span className="status-item run-status">
          <TerminalSquare size={13} />
          <span>{runText}</span>
        </span>
      ) : runText ? (
        <span className="status-item run-status">
          <TerminalSquare size={13} />
          <span>{runText}</span>
        </span>
      ) : null}
      {cursor ? <span className="status-item">行 {cursor.line}，列 {cursor.column}</span> : null}
      <span className="status-item">UTF-8</span>
      <span className="status-item">C++</span>
    </footer>
  );
}
