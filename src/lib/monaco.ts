import * as monaco from "monaco-editor";
import { loader } from "@monaco-editor/react";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";

import { lspComplete } from "./api";
import type { CompletionItemDto, TextRange } from "./types";

const LSP_KIND_TO_MONACO: Record<number, monaco.languages.CompletionItemKind> = {
  1: monaco.languages.CompletionItemKind.Text,
  2: monaco.languages.CompletionItemKind.Method,
  3: monaco.languages.CompletionItemKind.Function,
  4: monaco.languages.CompletionItemKind.Constructor,
  5: monaco.languages.CompletionItemKind.Field,
  6: monaco.languages.CompletionItemKind.Variable,
  7: monaco.languages.CompletionItemKind.Class,
  8: monaco.languages.CompletionItemKind.Interface,
  9: monaco.languages.CompletionItemKind.Module,
  10: monaco.languages.CompletionItemKind.Property,
  11: monaco.languages.CompletionItemKind.Unit,
  12: monaco.languages.CompletionItemKind.Value,
  13: monaco.languages.CompletionItemKind.Enum,
  14: monaco.languages.CompletionItemKind.Keyword,
  15: monaco.languages.CompletionItemKind.Snippet,
  16: monaco.languages.CompletionItemKind.Color,
  17: monaco.languages.CompletionItemKind.File,
  18: monaco.languages.CompletionItemKind.Reference,
  19: monaco.languages.CompletionItemKind.Folder,
  20: monaco.languages.CompletionItemKind.EnumMember,
  21: monaco.languages.CompletionItemKind.Constant,
  22: monaco.languages.CompletionItemKind.Struct,
  23: monaco.languages.CompletionItemKind.Event,
  24: monaco.languages.CompletionItemKind.Operator,
  25: monaco.languages.CompletionItemKind.TypeParameter,
};

let lspCompletionActive = false;
let completionSequence = 0;

export function setLspCompletionEnabled(active: boolean): void {
  lspCompletionActive = active;
}

export function monacoRange(range: TextRange): monaco.IRange {
  return {
    startLineNumber: range.start.line + 1,
    startColumn: range.start.character + 1,
    endLineNumber: range.end.line + 1,
    endColumn: range.end.character + 1,
  };
}

export function rangeToMonacoRange(range: TextRange): monaco.Range {
  return new monaco.Range(
    range.start.line + 1,
    range.start.character + 1,
    range.end.line + 1,
    range.end.character + 1,
  );
}

export function uriForPath(path: string): string {
  return monaco.Uri.file(path).toString();
}

function convertCompletion(
  item: CompletionItemDto,
  model: monaco.editor.ITextModel,
  position: monaco.Position,
): monaco.languages.CompletionItem {
  const word = model.getWordUntilPosition(position);
  const defaultRange = new monaco.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
  const textEdit = item.textEdit;
  const range = textEdit ? rangeToMonacoRange(textEdit.range) : defaultRange;
  const insertText = textEdit?.newText ?? item.insertText ?? item.label;
  const rules =
    item.insertTextFormat === 2
      ? { insertTextRules: monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet }
      : {};
  const tags = item.deprecated ? { tags: [monaco.languages.CompletionItemTag.Deprecated] } : {};
  const documentation = item.documentation
    ? { value: item.documentation, isTrusted: false, supportThemeIcons: false }
    : undefined;
  return {
    label: {
      label: item.label,
      detail: item.detail ? ` ${item.detail}` : undefined,
      description: undefined,
    },
    kind: item.kind ? LSP_KIND_TO_MONACO[item.kind] ?? monaco.languages.CompletionItemKind.Text : monaco.languages.CompletionItemKind.Text,
    detail: item.detail ?? undefined,
    documentation,
    insertText,
    filterText: item.filterText ?? item.label,
    sortText: item.sortText ?? item.label,
    preselect: item.preselect,
    range,
    ...rules,
    ...tags,
  } as monaco.languages.CompletionItem;
}

function completionProvider(): monaco.languages.CompletionItemProvider {
  return {
    triggerCharacters: [".", ">", ":", "<", "\"", "/", " "],
    provideCompletionItems(model, position) {
      if (!lspCompletionActive || model.uri.scheme !== "file") {
        return { suggestions: [] };
      }
      const uri = model.uri.toString();
      const mySequence = ++completionSequence;
      return new Promise((resolve) => {
        window.setTimeout(async () => {
          if (mySequence !== completionSequence) {
            resolve({ suggestions: [], incomplete: false });
            return;
          }
          try {
            const result = await lspComplete(uri, position.lineNumber - 1, position.column - 1);
            const suggestions = result.items.map((item) => convertCompletion(item, model, position));
            resolve({ suggestions, incomplete: result.incomplete });
          } catch {
            resolve({ suggestions: [], incomplete: false });
          }
        }, 70);
      });
    },
  };
}

export function initMonaco(): void {
  const flag = "__cppeditorMonacoInitialized";
  if ((window as unknown as Record<string, unknown>)[flag]) {
    return;
  }
  (window as unknown as Record<string, unknown>)[flag] = true;

  (globalThis as unknown as { MonacoEnvironment?: monaco.Environment }).MonacoEnvironment = {
    getWorker() {
      return new EditorWorker();
    },
  };

  monaco.editor.defineTheme("cppeditor-dark", {
    base: "vs-dark",
    inherit: true,
    rules: [
      { token: "comment", foreground: "6A9955" },
      { token: "keyword", foreground: "C586C0" },
      { token: "type", foreground: "4EC9B0" },
      { token: "string", foreground: "CE9178" },
    ],
    colors: {
      "editor.background": "#1e1e1e",
      "editor.foreground": "#d4d4d4",
      "editorLineNumber.foreground": "#858585",
      "editorCursor.foreground": "#aeafad",
      "editor.selectionBackground": "#264f78",
      "editor.inactiveSelectionBackground": "#3a3d41",
      "editorSuggestWidget.background": "#252526",
      "editorSuggestWidget.border": "#454545",
      "editorSuggestWidget.selectedBackground": "#04395e",
      "editorHoverWidget.background": "#252526",
      "editorHoverWidget.border": "#454545",
    },
  });
  monaco.editor.defineTheme("cppeditor-light", {
    base: "vs",
    inherit: true,
    rules: [],
    colors: {
      "editor.background": "#ffffff",
      "editor.foreground": "#1f1f1f",
      "editorSuggestWidget.background": "#f3f3f3",
      "editorSuggestWidget.border": "#cecece",
      "editorSuggestWidget.selectedBackground": "#d6ebff",
    },
  });

  loader.config({ monaco });
  monaco.languages.registerCompletionItemProvider("cpp", completionProvider());

  // The bundled Maple Mono font is loaded by CSS. Monaco measures glyph widths
  // when it first renders, so remeasure once the web fonts are ready.
  if (typeof document !== "undefined" && "fonts" in document) {
    const remeasure = () => {
      if (monaco.editor) monaco.editor.remeasureFonts();
    };
    void document.fonts.load('400 14px "Maple Mono"').then(remeasure).catch(() => undefined);
    void document.fonts.load('700 14px "Maple Mono"').then(remeasure).catch(() => undefined);
    void document.fonts.ready.then(remeasure).catch(() => undefined);
  }
}

export function setMonacoTheme(theme: string): void {
  monaco.editor.setTheme(theme === "light" ? "cppeditor-light" : "cppeditor-dark");
}

export { monaco };
