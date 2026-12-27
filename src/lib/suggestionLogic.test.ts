import { describe, expect, it } from "vitest";

import type { Diagnostic, SuggestionDto } from "./types";
import { canApplySuggestion, combineSuggestionCards } from "./suggestionLogic";

function warning(source: string, code: string, line = 1): Diagnostic {
  return {
    file: "C:\\work\\main.cpp",
    range: { start: { line, character: 4 }, end: { line, character: 8 } },
    severity: "warning",
    source,
    code,
    message: `${code} warning`,
    category: "simplify",
    explanation: "更简洁",
    version: 3,
  };
}

function local(): SuggestionDto {
  return {
    id: "local:S2:3",
    ruleId: "S2",
    title: "索引循环改为范围 for",
    message: "可改",
    explanation: "更清晰",
    category: "simplify",
    source: "local",
    range: { start: { line: 2, character: 4 }, end: { line: 2, character: 8 } },
    edit: { range: { start: { line: 2, character: 4 }, end: { line: 2, character: 8 } }, newText: "x" },
    autoApplicable: true,
    docVersion: 3,
  };
}

describe("combineSuggestionCards", () => {
  it("turns every warning into a categorized card", () => {
    const cards = combineSuggestionCards([warning("compiler", "unused-variable")], [], [], 3);
    expect(cards).toHaveLength(1);
    expect(cards[0].category).toBe("simplify");
    expect(cards[0].title).toBe("未使用的变量");
    expect(cards[0].autoApplicable).toBe(false);
  });

  it("deduplicates the same compiler/clangd warning and prefers compiler", () => {
    const cards = combineSuggestionCards(
      [warning("compiler", "unused-variable")],
      [warning("clangd", "unused-variable")],
      [],
      3,
    );
    expect(cards).toHaveLength(1);
    expect(cards[0].source).toBe("compiler");
  });

  it("keeps distinct warnings at different positions", () => {
    const cards = combineSuggestionCards(
      [warning("compiler", "unused-variable", 1)],
      [warning("clangd", "shadow", 2)],
      [],
      3,
    );
    expect(cards).toHaveLength(2);
    expect(cards.map((c) => c.category)).toEqual(["simplify", "simplify"]);
  });

  it("does not show cards for a stale document version", () => {
    const card = local();
    const cards = combineSuggestionCards([], [], [card], 4);
    expect(cards).toHaveLength(0);
    expect(cards.some((c) => c.id === card.id)).toBe(false);
  });

  it("sorts cards by position", () => {
    const cards = combineSuggestionCards(
      [warning("compiler", "unused-variable", 5)],
      [warning("clangd", "shadow", 1)],
      [local()],
      3,
    );
    expect(cards.map((c) => c.range.start.line)).toEqual([1, 2, 5]);
  });
});

describe("canApplySuggestion", () => {
  it("rejects stale and advisory suggestions", () => {
    const card = local();
    expect(canApplySuggestion(card, 3)).toBe(true);
    expect(canApplySuggestion(card, 4)).toBe(false);
    expect(canApplySuggestion({ ...card, autoApplicable: false }, 3)).toBe(false);
    expect(canApplySuggestion({ ...card, edit: null }, 3)).toBe(false);
  });
});
