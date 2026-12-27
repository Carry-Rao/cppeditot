import { Braces, Gauge, MapPin, ShieldAlert, Sparkles, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";

import type { SuggestionDto, WarningCategory } from "../lib/types";
import { CATEGORY_LABELS } from "../lib/format";

interface SuggestionsPanelProps {
  cards: SuggestionDto[];
  parseError: boolean;
  tooLarge: boolean;
  analyzing: boolean;
  onApply: (card: SuggestionDto) => void;
  onCopy: (card: SuggestionDto) => void;
  onJump: (card: SuggestionDto) => void;
}

const CATEGORY_ORDER: WarningCategory[] = ["simplify", "safety", "performance", "macro", "other"];

function CategoryIcon({ category }: { category: WarningCategory }) {
  const props = { size: 15, className: `category-icon category-${category}` };
  switch (category) {
    case "simplify":
      return <Sparkles {...props} />;
    case "safety":
      return <ShieldAlert {...props} />;
    case "performance":
      return <Gauge {...props} />;
    case "macro":
      return <Braces {...props} />;
    default:
      return <TriangleAlert {...props} />;
  }
}

function sourceLabel(source: string): string {
  if (source === "local") return "本地规则";
  if (source === "clangd") return "clangd";
  if (source === "compiler") return "编译器";
  return source;
}

function isWarningCard(card: SuggestionDto): boolean {
  return card.source === "clangd" || card.source === "compiler";
}

export function SuggestionsPanel({
  cards,
  parseError,
  tooLarge,
  analyzing,
  onApply,
  onCopy,
  onJump,
}: SuggestionsPanelProps) {
  const [filter, setFilter] = useState<WarningCategory | "all">("all");

  useEffect(() => {
    if (filter !== "all" && !cards.some((card) => card.category === filter)) {
      setFilter("all");
    }
  }, [cards, filter]);

  const counts = new Map<WarningCategory, number>();
  for (const card of cards) {
    counts.set(card.category, (counts.get(card.category) ?? 0) + 1);
  }
  const shown = filter === "all" ? cards : cards.filter((card) => card.category === filter);

  return (
    <div className="suggestions-panel">
      <div className="sidebar-title">
        <span>简化与安全建议</span>
        <span className="count-pill">{cards.length}</span>
      </div>
      <div className="suggestion-filters">
        <button className={`filter-chip ${filter === "all" ? "active" : ""}`} onClick={() => setFilter("all")}>
          全部 {cards.length}
        </button>
        {CATEGORY_ORDER.map((category) => {
          const count = counts.get(category) ?? 0;
          if (!count && filter !== category) return null;
          return (
            <button
              key={category}
              className={`filter-chip ${filter === category ? "active" : ""}`}
              onClick={() => setFilter(category)}
            >
              {CATEGORY_LABELS[category]} {count}
            </button>
          );
        })}
      </div>
      <div className="suggestion-list">
        {tooLarge ? (
          <div className="panel-note">
            文件超过约 1 MiB，已暂停结构化简化分析；编译和 clangd 诊断仍然可用。
          </div>
        ) : null}
        {parseError ? (
          <div className="panel-note">
            语法还未完整，本地简化规则已暂停，避免误报。下面仍会显示可用的编译器或 clangd 警告。
          </div>
        ) : null}
        {analyzing ? <div className="panel-note subtle">正在分析当前文件…</div> : null}
        {shown.length === 0 ? (
          <div className="empty-panel">
            <Sparkles size={22} />
            <p>暂时没有建议</p>
            <span className="muted">
              这里会集中展示编译器/LSP 警告以及如何把代码写得更简洁、更安全或更快的建议。
            </span>
          </div>
        ) : (
          shown.map((card) => (
            <article key={card.id} className="suggestion-card">
              <div className="suggestion-head">
                <CategoryIcon category={card.category} />
                <div className="suggestion-heading">
                  <div className="suggestion-title">{card.title}</div>
                  <div className="suggestion-tags">
                    <span className={`category-tag category-${card.category}`}>{CATEGORY_LABELS[card.category]}</span>
                    <span className={`source-tag source-${card.source}`}>{sourceLabel(card.source)}</span>
                    {card.ruleId ? <span className="rule-tag">{card.ruleId}</span> : null}
                    {isWarningCard(card) ? (
                      <span className="rule-tag">第 {card.range.start.line + 1} 行</span>
                    ) : null}
                  </div>
                </div>
              </div>
              <p className="suggestion-message">{card.message}</p>
              {card.explanation ? <p className="suggestion-explanation">{card.explanation}</p> : null}
              {card.edit ? (
                <pre className="suggestion-code" aria-label="建议写法">
                  {card.edit.newText}
                </pre>
              ) : null}
              <div className="suggestion-actions">
                <button className="small-button" onClick={() => onJump(card)}>
                  <MapPin size={13} /> 定位
                </button>
                {card.edit && card.autoApplicable ? (
                  <button className="small-button primary" onClick={() => onApply(card)}>
                    应用
                  </button>
                ) : null}
                {card.edit && !card.autoApplicable ? (
                  <button className="small-button" onClick={() => onCopy(card)}>
                    复制建议
                  </button>
                ) : null}
              </div>
            </article>
          ))
        )}
      </div>
    </div>
  );
}
