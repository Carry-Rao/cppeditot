import { CircleX, Info, TriangleAlert } from "lucide-react";

import type { Diagnostic, DiagnosticSeverity } from "../lib/types";

interface ProblemsPanelProps {
  diagnostics: Diagnostic[];
  onOpen: (diagnostic: Diagnostic) => void;
}

function SeverityIcon({ severity }: { severity: DiagnosticSeverity }) {
  if (severity === "error") return <CircleX size={15} className="severity-error" />;
  if (severity === "warning") return <TriangleAlert size={15} className="severity-warning" />;
  return <Info size={15} className="severity-info" />;
}

function sourceLabel(source: string): string {
  if (source === "clangd") return "clangd";
  if (source === "compiler") return "编译器";
  return source;
}

export function ProblemsPanel({ diagnostics, onOpen }: ProblemsPanelProps) {
  if (diagnostics.length === 0) {
    return (
      <div className="empty-panel">
        <div className="empty-check">✓</div>
        <p>没有问题</p>
        <span className="muted">编译错误、clangd 诊断和所有警告会出现在这里。</span>
      </div>
    );
  }
  return (
    <div className="problems-list" role="list">
      {diagnostics.map((diag, index) => (
        <button
          key={`${diag.file}:${diag.range.start.line}:${diag.range.start.character}:${diag.code ?? diag.message}:${diag.source}:${index}`}
          className="problem-row"
          onClick={() => onOpen(diag)}
          title={`${diag.file}:${diag.range.start.line + 1}:${diag.range.start.character + 1}`}
          role="listitem"
        >
          <SeverityIcon severity={diag.severity} />
          <span className="problem-message">{diag.message}</span>
          {diag.code ? <span className="problem-code">{diag.code}</span> : null}
          <span className="problem-source">{sourceLabel(diag.source)}</span>
          <span className="problem-location">
            {diag.file.replace(/\\/g, "/").split("/").pop()}:{diag.range.start.line + 1}:{diag.range.start.character + 1}
          </span>
        </button>
      ))}
    </div>
  );
}
