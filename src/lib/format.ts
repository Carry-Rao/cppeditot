import type { CompilerInfo, CompilerSource, Diagnostic, OpenDocument, WarningCategory } from "./types";

export const SOURCE_LABELS: Record<CompilerSource, string> = {
  system: "系统",
  local: "本地安装",
  systemManaged: "系统目录安装",
  loaded: "加载目录",
};

export const CATEGORY_LABELS: Record<WarningCategory, string> = {
  simplify: "更简洁",
  safety: "安全",
  performance: "性能",
  macro: "宏",
  other: "其他警告",
};

export const RULE_DEFINITIONS: { id: string; title: string; description: string }[] = [
  { id: "S1", title: "合并布尔返回", description: "把 if/else 中直接返回 true/false 的分支合并为一条 return。" },
  { id: "S2", title: "索引循环改范围 for", description: "仅用下标访问容器的循环可改成范围 for。" },
  { id: "S3", title: "避免 std::endl", description: "不需要立即刷新时，用 '\\n' 代替 std::endl。" },
  { id: "S4", title: "去掉 return 后面的 else", description: "提前返回后的 else 是多余的缩进层级。" },
  { id: "S5", title: "合并嵌套 if", description: "外层只包含一个内层 if 时可以合并条件。" },
  { id: "M1", title: "类型宏改 using", description: "简单类型宏可改成 using 别名。" },
  { id: "M2", title: "函数式宏改 inline 函数", description: "纯表达式宏可考虑改成模板 inline 函数。" },
  { id: "M3", title: "常量宏改 constexpr", description: "字面量常量宏可改成 inline constexpr。" },
  { id: "N1", title: "避免 using namespace std", description: "改成按需的 using std::xxx;" },
  { id: "P1", title: "位运算微优化（默认关闭）", description: "可读性优先。仅对大于 2 的 2 的幂（如 %4）给出可选提示；%2、*2、/2 不会提示。" },
];

const WARNING_TITLES: Record<string, string> = {
  "unused-variable": "未使用的变量",
  "unused-but-set-variable": "赋值但未读取的变量",
  "unused-parameter": "未使用的参数",
  "unused-function": "未使用的函数",
  "unused-value": "未使用的表达式结果",
  "redundant-decls": "重复声明",
  "redundant-declaration": "重复声明",
  shadow: "变量遮蔽",
  conversion: "隐式数值转换",
  "sign-conversion": "有符号/无符号转换",
  "sign-compare": "有符号/无符号比较",
  format: "格式串不匹配",
  "format-security": "格式串安全问题",
  "format-nonliteral": "非常量格式串",
  uninitialized: "变量可能未初始化",
  "maybe-uninitialized": "变量可能未初始化",
  "return-type": "缺少返回值",
  "misleading-indentation": "缩进可能误导",
  "dangling-reference": "悬空引用风险",
  "array-bounds": "数组越界风险",
  "null-dereference": "空指针解引用风险",
  "stringop-overflow": "字符串操作可能越界",
  "pessimizing-move": "多余的 std::move",
  "redundant-move": "重复 std::move",
  "performance-unnecessary-value-param": "不必要的按值传参",
  "performance-for-range-copy": "范围 for 中的不必要拷贝",
  "narrowing-conversions": "窄化转换",
  "implicit-fallthrough": "隐式贯穿 switch 分支",
};

export function warningTitle(code?: string | null): string {
  if (!code) return "编译器警告";
  return WARNING_TITLES[code] ?? `警告 ${code}`;
}

export function basename(path: string): string {
  const normalized = path.replace(/\\/g, "/").replace(/\/+$/, "");
  return normalized.slice(normalized.lastIndexOf("/") + 1) || normalized;
}

export function dirname(path: string): string {
  const normalized = path.replace(/\\/g, "/").replace(/\/+$/, "");
  const index = normalized.lastIndexOf("/");
  if (index < 0) return ".";
  if (index === 0) return "/";
  const base = normalized.slice(0, index);
  if (/^[A-Za-z]:$/.test(base)) return `${base}/`;
  return base;
}

export function joinPath(parent: string, child: string): string {
  const sep = parent.includes("\\") && !parent.includes("/") ? "\\" : "/";
  const trimmed = parent.replace(/[\\/]+$/, "");
  return `${trimmed}${sep}${child}`;
}

export function isCppSource(path: string | null): boolean {
  return !!path && /\.(cpp|cc|cxx)$/i.test(path);
}

export function isCppLike(path: string | null): boolean {
  return !!path && /\.(cpp|cc|cxx|c|h|hh|hpp|hxx)$/i.test(path);
}

export function languageForPath(path: string | null): string {
  if (isCppLike(path)) return "cpp";
  if (!path) return "cpp";
  if (/\.json$/i.test(path)) return "json";
  if (/\.md$/i.test(path)) return "markdown";
  if (/\.(txt|log)$/i.test(path)) return "plaintext";
  return "plaintext";
}

export function formatBytes(bytes?: number | null): string {
  if (bytes == null) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatSource(source: CompilerSource): string {
  return SOURCE_LABELS[source] ?? source;
}

export function formatCategory(category: WarningCategory): string {
  return CATEGORY_LABELS[category] ?? "其他警告";
}

export function compilerSortKey(compiler: CompilerInfo): number {
  const sourceRank = { system: 0, systemManaged: 1, local: 2, loaded: 3 }[compiler.source] ?? 9;
  return sourceRank * 100 + (compiler.family === "gcc" ? 0 : 1);
}

export function normalizePathKey(path: string): string {
  return path.replace(/\\/g, "/").replace(/\/+/g, "/").replace(/\/$/, "");
}

export function compareDocsByPath(a: OpenDocument, b: OpenDocument): number {
  return (a.path ?? a.name).localeCompare(b.path ?? b.name);
}

export function categoryOfDiagnostic(diag: Diagnostic): WarningCategory {
  return (diag.category ?? "other") as WarningCategory;
}

export function diagnosticKey(diag: Pick<Diagnostic, "file" | "range" | "code" | "message">): string {
  const code = diag.code ?? diag.message.trim().toLowerCase();
  return `${normalizePathKey(diag.file)}:${diag.range.start.line}:${diag.range.start.character}:${code}`;
}
