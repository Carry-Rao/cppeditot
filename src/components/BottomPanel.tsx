import { ChevronDown, CircleX, Play, Terminal, TriangleAlert, X } from "lucide-react";

import type { BottomTab, Diagnostic } from "../lib/types";
import { ProblemsPanel } from "./ProblemsPanel";
import { RunTerminal } from "./RunTerminal";

interface BottomPanelProps {
  visible: boolean;
  activeTab: BottomTab;
  onTabChange: (tab: BottomTab) => void;
  onClose: () => void;
  problems: Diagnostic[];
  buildOutput: string;
  buildStatus: "idle" | "compiling" | "success" | "error";
  runId: string | null;
  running: boolean;
  theme: string;
  onOpenDiagnostic: (diagnostic: Diagnostic) => void;
}

export function BottomPanel({
  visible,
  activeTab,
  onTabChange,
  onClose,
  problems,
  buildOutput,
  buildStatus,
  runId,
  running,
  theme,
  onOpenDiagnostic,
}: BottomPanelProps) {
  const errorCount = problems.filter((d) => d.severity === "error").length;
  const warningCount = problems.filter((d) => d.severity === "warning").length;
  return (
    <div className={`bottom-panel ${visible ? "" : "hidden"}`}>
      <div className="panel-tabs">
        <button className={`panel-tab ${activeTab === "problems" ? "active" : ""}`} onClick={() => onTabChange("problems")}>
          <TriangleAlert size={14} />
          <span>问题</span>
          {errorCount + warningCount > 0 ? (
            <span className="panel-badge">
              {errorCount ? <span className="badge-error">{errorCount}</span> : null}
              {warningCount ? <span className="badge-warning">{warningCount}</span> : null}
            </span>
          ) : null}
        </button>
        <button className={`panel-tab ${activeTab === "output" ? "active" : ""}`} onClick={() => onTabChange("output")}>
          <Terminal size={14} />
          <span>输出</span>
          {buildStatus === "compiling" ? <span className="mini-spinner" /> : null}
        </button>
        <button className={`panel-tab ${activeTab === "run" ? "active" : ""}`} onClick={() => onTabChange("run")}>
          <Play size={14} />
          <span>运行</span>
          {running ? <span className="running-dot" /> : null}
        </button>
        <div className="panel-tab-spacer" />
        {activeTab === "problems" && errorCount > 0 ? (
          <span className="panel-summary error">
            <CircleX size={13} /> {errorCount} 个错误
          </span>
        ) : null}
        <button className="icon-button panel-close" onClick={onClose} title="收起面板" aria-label="收起面板">
          <X size={14} />
        </button>
        <ChevronDown size={14} className="panel-collapse-hint" />
      </div>

      <div className={`panel-pane ${activeTab === "problems" ? "" : "hidden"}`}>
        <ProblemsPanel diagnostics={problems} onOpen={onOpenDiagnostic} />
      </div>
      <div className={`panel-pane output-pane ${activeTab === "output" ? "" : "hidden"}`}>
        {buildOutput ? (
          <pre className="output-text">{buildOutput}</pre>
        ) : (
          <div className="empty-panel">
            <Terminal size={22} />
            <p>还没有编译输出</p>
            <span className="muted">按 F5 或点击工具栏的“编译并运行”，编译器输出会显示在这里。</span>
          </div>
        )}
      </div>
      <div className={`panel-pane terminal-pane ${activeTab === "run" ? "" : "hidden"}`}>
        <RunTerminal runId={runId} running={running} visible={visible && activeTab === "run"} theme={theme} />
      </div>
    </div>
  );
}
