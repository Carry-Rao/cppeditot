import { ChevronDown, ChevronRight, FileCode2, FilePlus2, FileText, Folder, FolderOpen, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";

import { listDir } from "../lib/api";
import type { FileEntry, WorkspaceInfo } from "../lib/types";
import { joinPath } from "../lib/format";

interface ExplorerProps {
  workspace: WorkspaceInfo | null;
  activePath: string | null;
  onOpenFolder: () => void;
  onOpenFileDialog: () => void;
  onNewUntitled: () => void;
  onOpenFile: (path: string) => void;
  onRefresh: () => Promise<void>;
  onToast: (message: string, kind?: "info" | "error") => void;
}

function iconFor(entry: FileEntry, expanded: boolean) {
  if (entry.isDir) {
    return expanded ? <FolderOpen size={15} className="tree-icon folder" /> : <Folder size={15} className="tree-icon folder" />;
  }
  if (/\.(cpp|cc|cxx|c|h|hh|hpp|hxx)$/i.test(entry.name)) {
    return <FileCode2 size={15} className="tree-icon code" />;
  }
  return <FileText size={15} className="tree-icon" />;
}

export function Explorer({
  workspace,
  activePath,
  onOpenFolder,
  onOpenFileDialog,
  onNewUntitled,
  onOpenFile,
  onRefresh,
  onToast,
}: ExplorerProps) {
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [children, setChildren] = useState<Record<string, FileEntry[]>>({});
  const [loading, setLoading] = useState<Set<string>>(new Set());
  const [refreshing, setRefreshing] = useState(false);

  useEffect(() => {
    setExpanded(new Set());
    setChildren({});
    setLoading(new Set());
  }, [workspace?.root]);

  async function toggleDir(entry: FileEntry) {
    if (expanded.has(entry.path)) {
      const next = new Set(expanded);
      next.delete(entry.path);
      setExpanded(next);
      return;
    }
    const nextExpanded = new Set(expanded).add(entry.path);
    setExpanded(nextExpanded);
    if (children[entry.path]) return;
    setLoading((prev) => new Set(prev).add(entry.path));
    try {
      const items = await listDir(entry.path);
      setChildren((prev) => ({ ...prev, [entry.path]: items }));
    } catch (error) {
      onToast(String(error), "error");
      const next = new Set(expanded);
      next.delete(entry.path);
      setExpanded(next);
    } finally {
      setLoading((prev) => {
        const next = new Set(prev);
        next.delete(entry.path);
        return next;
      });
    }
  }

  async function refresh() {
    setRefreshing(true);
    try {
      await onRefresh();
      setExpanded(new Set());
      setChildren({});
    } catch (error) {
      onToast(String(error), "error");
    } finally {
      setRefreshing(false);
    }
  }

  function renderEntries(entries: FileEntry[], depth: number) {
    return entries.map((entry) => {
      const isExpanded = expanded.has(entry.path);
      const isLoading = loading.has(entry.path);
      const isActive = !entry.isDir && activePath === entry.path;
      return (
        <div key={entry.path} className="tree-branch">
          <div
            className={`tree-row ${isActive ? "active" : ""}`}
            style={{ paddingLeft: `${8 + depth * 14}px` }}
            onClick={() => (entry.isDir ? void toggleDir(entry) : onOpenFile(entry.path))}
            title={entry.path}
            role="button"
            tabIndex={0}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                if (entry.isDir) void toggleDir(entry);
                else onOpenFile(entry.path);
              }
            }}
          >
            <span className="tree-chevron">
              {entry.isDir ? isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} /> : null}
            </span>
            {iconFor(entry, isExpanded)}
            <span className="tree-name">{entry.name}</span>
            {isLoading ? <span className="tree-loading">…</span> : null}
          </div>
          {entry.isDir && isExpanded ? (
            children[entry.path] ? (
              children[entry.path].length ? (
                renderEntries(children[entry.path], depth + 1)
              ) : (
                <div className="tree-empty" style={{ paddingLeft: `${28 + depth * 14}px` }}>
                  （空目录）
                </div>
              )
            ) : (
              <div className="tree-empty" style={{ paddingLeft: `${28 + depth * 14}px` }}>
                正在读取…
              </div>
            )
          ) : null}
        </div>
      );
    });
  }

  return (
    <div className="explorer">
      <div className="sidebar-title">
        <span>资源管理器</span>
        <div className="sidebar-actions">
          <button className="icon-button" title="新建未命名文件" onClick={onNewUntitled}>
            <FilePlus2 size={15} />
          </button>
          <button className="icon-button" title="刷新" onClick={() => void refresh()} disabled={!workspace || refreshing}>
            <RefreshCw size={14} className={refreshing ? "spin" : ""} />
          </button>
        </div>
      </div>
      {workspace ? (
        <>
          <div className="workspace-root" title={workspace.root}>
            <FolderOpen size={15} className="folder" />
            <span>{workspace.root.split(/[\\/]/).filter(Boolean).pop() ?? workspace.root}</span>
          </div>
          <div className="tree" role="tree">
            {workspace.entries.length ? renderEntries(workspace.entries, 0) : <div className="tree-empty">文件夹为空</div>}
          </div>
        </>
      ) : (
        <div className="empty-sidebar">
          <p>尚未打开文件夹</p>
          <p className="muted">打开一个 C++ 文件夹，或直接打开源文件开始编辑。</p>
          <button className="button primary" onClick={onOpenFolder}>
            打开文件夹
          </button>
          <button className="button" onClick={onOpenFileDialog}>
            打开文件…
          </button>
        </div>
      )}
      <div className="explorer-footer">
        <button className="link-button" onClick={onOpenFolder}>
          打开其他文件夹…
        </button>
      </div>
    </div>
  );
}
