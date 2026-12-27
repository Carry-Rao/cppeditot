import Editor, { type OnMount } from "@monaco-editor/react";
import { FileCode2, FolderOpen, Plus, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type * as Monaco from "monaco-editor";

import { monaco, monacoRange, rangeToMonacoRange } from "../lib/monaco";
import type { Diagnostic, OpenDocument, SuggestionDto } from "../lib/types";
import { CATEGORY_LABELS } from "../lib/format";

export interface RevealRequest {
  uri: string;
  line: number;
  column: number;
  nonce: number;
}

interface EditorPaneProps {
  docs: OpenDocument[];
  activeDoc: OpenDocument | null;
  markers: Diagnostic[];
  gutterSuggestions: SuggestionDto[];
  theme: string;
  fontSize: number;
  revealRequest: RevealRequest | null;
  onActivate: (id: string) => void;
  onClose: (id: string) => void;
  onChange: (value: string) => void;
  onCursor: (cursor: { line: number; column: number }) => void;
  onEditorReady: (editor: Monaco.editor.IStandaloneCodeEditor | null) => void;
  onOpenFolder: () => void;
  onOpenFile: () => void;
  onNewUntitled: () => void;
}

function severityToMarker(severity: Diagnostic["severity"]): Monaco.MarkerSeverity {
  switch (severity) {
    case "error":
      return monaco.MarkerSeverity.Error;
    case "warning":
      return monaco.MarkerSeverity.Warning;
    case "info":
      return monaco.MarkerSeverity.Info;
    case "hint":
      return monaco.MarkerSeverity.Hint;
    default:
      return monaco.MarkerSeverity.Info;
  }
}

const EDITOR_OPTIONS: Monaco.editor.IStandaloneEditorConstructionOptions = {
  fontFamily: "'Maple Mono', 'JetBrains Mono', 'Fira Code', 'Cascadia Code', Consolas, monospace",
  tabSize: 4,
  insertSpaces: true,
  minimap: { enabled: true, renderCharacters: false },
  glyphMargin: true,
  folding: true,
  automaticLayout: true,
  scrollBeyondLastLine: false,
  fixedOverflowWidgets: true,
  quickSuggestions: { other: true, comments: false, strings: false },
  suggestOnTriggerCharacters: true,
  tabCompletion: "on",
  acceptSuggestionOnEnter: "off",
  snippetSuggestions: "top",
  wordBasedSuggestions: "currentDocument",
  renderWhitespace: "selection",
  bracketPairColorization: { enabled: true },
  scrollbar: { verticalScrollbarSize: 12, horizontalScrollbarSize: 12 },
  padding: { top: 8, bottom: 8 },
  stickyScroll: { enabled: false },
  fontLigatures: true,
};

export function EditorPane({
  docs,
  activeDoc,
  markers,
  gutterSuggestions,
  theme,
  fontSize,
  revealRequest,
  onActivate,
  onClose,
  onChange,
  onCursor,
  onEditorReady,
  onOpenFolder,
  onOpenFile,
  onNewUntitled,
}: EditorPaneProps) {
  const [editor, setEditor] = useState<Monaco.editor.IStandaloneCodeEditor | null>(null);
  const [model, setModel] = useState<Monaco.editor.ITextModel | null>(null);
  const editorRef = useRef<Monaco.editor.IStandaloneCodeEditor | null>(null);
  const onCursorRef = useRef(onCursor);
  onCursorRef.current = onCursor;
  const decorationIdsRef = useRef(new Map<string, string[]>());
  const onEditorReadyRef = useRef(onEditorReady);
  onEditorReadyRef.current = onEditorReady;

  const options = useMemo(() => ({
    ...EDITOR_OPTIONS,
    fontSize,
    wordBasedSuggestions: "currentDocument" as const,
  }), [fontSize]);

  const onMount: OnMount = (instance) => {
    editorRef.current = instance;
    setEditor(instance);
    setModel(instance.getModel());
    onEditorReadyRef.current(instance);
    const position = instance.getPosition();
    if (position) {
      onCursorRef.current({ line: position.lineNumber, column: position.column });
    }
    instance.focus();
  };

  useEffect(() => {
    return () => {
      if (editorRef.current) {
        onEditorReadyRef.current(null);
      }
      editorRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (docs.length === 0) {
      onEditorReadyRef.current(null);
    }
    const uris = new Set(docs.map((doc) => doc.uri));
    for (const uri of decorationIdsRef.current.keys()) {
      if (!uris.has(uri)) decorationIdsRef.current.delete(uri);
    }
  }, [docs]);

  useEffect(() => {
    if (!editor) return;
    const modelDisposable = editor.onDidChangeModel(() => {
      setModel(editor.getModel());
      const position = editor.getPosition();
      if (position) {
        onCursorRef.current({ line: position.lineNumber, column: position.column });
      }
    });
    const cursorDisposable = editor.onDidChangeCursorPosition((event) => {
      onCursorRef.current({ line: event.position.lineNumber, column: event.position.column });
    });
    return () => {
      modelDisposable.dispose();
      cursorDisposable.dispose();
    };
  }, [editor]);

  useEffect(() => {
    if (!model) return;
    const modelMarkers: Monaco.editor.IMarkerData[] = markers.map((diagnostic) => ({
      severity: severityToMarker(diagnostic.severity),
      startLineNumber: diagnostic.range.start.line + 1,
      startColumn: diagnostic.range.start.character + 1,
      endLineNumber: diagnostic.range.end.line + 1,
      endColumn: diagnostic.range.end.character + 1,
      message: diagnostic.message,
      source: diagnostic.source,
      code: diagnostic.code ?? undefined,
    }));
    monaco.editor.setModelMarkers(model, "cppeditor", modelMarkers);
  }, [model, markers]);

  useEffect(() => {
    if (!editor || !model) return;
    const uri = model.uri.toString();
    const oldIds = decorationIdsRef.current.get(uri) ?? [];
    const decorations: Monaco.editor.IModelDeltaDecoration[] = gutterSuggestions
      .filter((suggestion) => suggestion.source === "local")
      .map((suggestion) => ({
        range: rangeToMonacoRange(suggestion.range),
        options: {
          glyphMarginClassName: `suggestion-glyph suggestion-glyph-${suggestion.category}`,
          glyphMarginHoverMessage: {
            value: `**${suggestion.title}** (${CATEGORY_LABELS[suggestion.category]})\n\n${suggestion.message}`,
          },
          overviewRuler: {
            color: "#cca700",
            position: monaco.editor.OverviewRulerLane.Right,
          },
        },
      }));
    const newIds = editor.deltaDecorations(oldIds, decorations);
    decorationIdsRef.current.set(uri, newIds);
  }, [editor, model, gutterSuggestions]);

  useEffect(() => {
    if (!editor || !revealRequest) return;
    if (editor.getModel()?.uri.toString() !== revealRequest.uri) return;
    const position = { lineNumber: Math.max(1, revealRequest.line + 1), column: Math.max(1, revealRequest.column + 1) };
    editor.setPosition(position);
    editor.revealLineInCenter(position.lineNumber);
    editor.focus();
  }, [editor, revealRequest, model]);

  const activeId = activeDoc?.id ?? null;

  if (docs.length === 0) {
    return (
      <div className="editor-empty">
        <div className="welcome-card">
          <div className="welcome-logo">
            <span className="welcome-bracket">&lt;</span>
            <span>+</span>
            <span className="welcome-bracket">&gt;</span>
          </div>
          <h1>CppEditor</h1>
          <p className="welcome-subtitle">带 GCC 16 获取向导、clangd 实时诊断和简化建议的 C++ 编辑器</p>
          <div className="welcome-actions">
            <button className="button primary" onClick={onOpenFolder}>
              <FolderOpen size={16} /> 打开文件夹
            </button>
            <button className="button" onClick={onOpenFile}>
              <FileCode2 size={16} /> 打开文件
            </button>
            <button className="button" onClick={onNewUntitled}>
              <Plus size={16} /> 新建文件
            </button>
          </div>
          <div className="welcome-grid">
            <div className="welcome-item">
              <strong>按需获取 GCC 16</strong>
              <span>检测到系统 g++/clang++ 就直接使用；没有时才询问系统安装、本地安装或加载目录。</span>
            </div>
            <div className="welcome-item">
              <strong>clangd LSP</strong>
              <span>边写边检查语法与类型，Tab 接受函数补全和参数占位符。</span>
            </div>
            <div className="welcome-item">
              <strong>会解释的建议</strong>
              <span>范围 for、布尔返回、宏改 using/inline、避免 using namespace std；用 `& 1` 判断奇偶时会提示优先写 `% 2`。每条都说明原因。</span>
            </div>
            <div className="welcome-item">
              <strong>在应用内交互运行</strong>
              <span>F5 编译并运行，程序在伪终端里等待 cin 输入；停止按钮结束程序。</span>
            </div>
          </div>
          <div className="shortcut-hint">
            <span><kbd>F5</kbd> 编译并运行</span>
            <span><kbd>Ctrl</kbd>+<kbd>Enter</kbd> 编译并运行</span>
            <span><kbd>Ctrl</kbd>+<kbd>S</kbd> 保存</span>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="editor-wrap">
      <div className="tabs" role="tablist">
        {docs.map((doc) => {
          const dirty = doc.content !== doc.savedContent;
          return (
            <div
              key={doc.id}
              role="tab"
              aria-selected={doc.id === activeId}
              className={`tab ${doc.id === activeId ? "active" : ""}`}
              onClick={() => onActivate(doc.id)}
              title={doc.path ?? doc.name}
            >
              <FileCode2 size={14} className="tab-icon" />
              <span className="tab-name">{doc.name}</span>
              {dirty ? <span className="dirty-dot" title="未保存" /> : null}
              <button
                className="tab-close"
                title="关闭标签"
                aria-label={`关闭 ${doc.name}`}
                onClick={(event) => {
                  event.stopPropagation();
                  onClose(doc.id);
                }}
              >
                <X size={13} />
              </button>
            </div>
          );
        })}
      </div>
      <div className="editor-host">
        <Editor
          height="100%"
          theme={theme === "light" ? "cppeditor-light" : "cppeditor-dark"}
          path={activeDoc?.uri}
          language={activeDoc?.language ?? "cpp"}
          value={activeDoc?.content ?? ""}
          options={options}
          loading={<div className="editor-loading">正在加载编辑器…</div>}
          onMount={onMount}
          onChange={(value) => {
            if (value !== undefined) onChange(value);
          }}
        />
      </div>
    </div>
  );
}
