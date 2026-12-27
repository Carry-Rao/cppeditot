import type { Diagnostic, SuggestionDto, WarningCategory } from "./types";
import { normalizePathKey, warningTitle } from "./format";

export function warningCardKey(diagnostic: Diagnostic): string {
  return `${normalizePathKey(diagnostic.file)}:${diagnostic.range.start.line}:${diagnostic.range.start.character}:${diagnostic.code ?? diagnostic.message}`;
}

/** Combine compiler/LSP warnings and local suggestions. Warnings from both sources are deduped
 * by file/position/code; compiler warnings win because the build is authoritative. */
export function combineSuggestionCards(
  buildWarnings: Diagnostic[],
  lspWarnings: Diagnostic[],
  localSuggestions: SuggestionDto[],
  docVersion: number | null,
): SuggestionDto[] {
  const seen = new Set<string>();
  const warningCards: SuggestionDto[] = [];
  for (const diagnostic of [...buildWarnings, ...lspWarnings]) {
    if (diagnostic.severity !== "warning") continue;
    const key = warningCardKey(diagnostic);
    if (seen.has(key)) continue;
    seen.add(key);
    warningCards.push({
      id: `warning:${diagnostic.source}:${key}`,
      ruleId: `W:${diagnostic.code ?? "warning"}`,
      title: warningTitle(diagnostic.code),
      message: diagnostic.message,
      explanation:
        diagnostic.explanation ??
        `来自${diagnostic.source === "clangd" ? " clangd " : "编译器的"}警告，请结合上下文检查。`,
      category: (diagnostic.category ?? "other") as WarningCategory,
      source: diagnostic.source,
      range: diagnostic.range,
      edit: null,
      autoApplicable: false,
      docVersion: docVersion ?? 0,
    });
  }
  return [...warningCards, ...localSuggestions]
    .filter((card) => docVersion === null || card.docVersion === docVersion)
    .sort(
      (a, b) =>
        a.range.start.line - b.range.start.line ||
        a.range.start.character - b.range.start.character ||
        a.ruleId.localeCompare(b.ruleId),
    );
}

/** A suggestion can be applied only when it is auto-safe and still matches the live document. */
export function canApplySuggestion(card: SuggestionDto, liveDocVersion: number): boolean {
  return Boolean(card.edit && card.autoApplicable && card.docVersion === liveDocVersion);
}
