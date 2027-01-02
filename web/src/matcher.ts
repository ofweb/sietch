// A rule's `match` as the editor shows it: one condition, or all or any of
// several, each of which can be negated. Deeper nesting is kept as written
// and edited in the config file.

import type { MatcherSpec } from "./api.generated";

export type Kind =
  | "glob"
  | "path"
  | "re"
  | "name"
  | "size>"
  | "size<"
  | "older"
  | "newer"
  | "type"
  | "marker"
  | "gitignored"
  | "plugin";

export const kinds: { kind: Kind; label: string; placeholder: string }[] = [
  { kind: "path", label: "Exact path", placeholder: "~/Documents/trip.pdf" },
  { kind: "glob", label: "Path matches", placeholder: "~/Documents/**" },
  { kind: "name", label: "Name matches", placeholder: "*.pdf" },
  { kind: "re", label: "Path matches regex", placeholder: "/(node_modules|target)(/|$)" },
  { kind: "size>", label: "Larger than", placeholder: "4G" },
  { kind: "size<", label: "Smaller than", placeholder: "10M" },
  { kind: "older", label: "Changed more than … ago", placeholder: "30d" },
  { kind: "newer", label: "Changed less than … ago", placeholder: "7d" },
  { kind: "type", label: "Is a", placeholder: "file" },
  { kind: "marker", label: "Folder contains", placeholder: ".nobackup" },
  { kind: "gitignored", label: "Ignored by git", placeholder: "" },
  { kind: "plugin", label: "Plugin matcher", placeholder: "name/matcher" },
];

export type Condition = { kind: Kind; value: string; not: boolean };
export type Join = "one" | "all" | "any";
export type Built = { join: Join; conditions: Condition[] };

const prefixes: [string, Kind][] = [
  ["glob:", "glob"],
  ["path:", "path"],
  ["re:", "re"],
  ["name:", "name"],
  ["size>", "size>"],
  ["size<", "size<"],
  ["older:", "older"],
  ["newer:", "newer"],
  ["type:", "type"],
  ["marker:", "marker"],
  ["plugin:", "plugin"],
];

function parse(expr: string): Omit<Condition, "not"> | null {
  if (expr === "gitignored") return { kind: "gitignored", value: "" };
  for (const [prefix, kind] of prefixes) {
    if (expr.startsWith(prefix)) return { kind, value: expr.slice(prefix.length) };
  }
  return null;
}

export function expression(condition: Condition): string {
  if (condition.kind === "path") return `path:${condition.value}`;
  if (condition.kind === "gitignored") return "gitignored";
  const prefix = prefixes.find(([, kind]) => kind === condition.kind)?.[0] ?? "";
  return `${prefix}${condition.value.trim()}`;
}

function condition(spec: MatcherSpec): Condition | null {
  if (typeof spec === "string") {
    const parsed = parse(spec);
    return parsed && { ...parsed, not: false };
  }
  if ("not" in spec && typeof spec.not === "string") {
    const parsed = parse(spec.not);
    return parsed && { ...parsed, not: true };
  }
  return null;
}

/** The editor's form of `spec`, or `null` when it's nested deeper. */
export function build(spec: MatcherSpec): Built | null {
  const one = condition(spec);
  if (one) return { join: "one", conditions: [one] };
  if (typeof spec === "string" || "not" in spec) return null;
  const [join, items] = "all" in spec ? (["all", spec.all] as const) : (["any", spec.any] as const);
  const conditions = items.map(condition);
  if (conditions.some((c) => c === null)) return null;
  return { join, conditions: conditions as Condition[] };
}

export function spec(built: Built): MatcherSpec {
  const item = (c: Condition): MatcherSpec =>
    c.not ? { not: expression(c) } : expression(c);
  const [first] = built.conditions;
  if (built.join === "one" && first) return item(first);
  const items = built.conditions.map(item);
  return built.join === "any" ? { any: items } : { all: items };
}

/** How the CLI writes a matcher: `all(glob:~/x/**, not(name:*.pdf))`. */
export function describe(spec: MatcherSpec): string {
  if (typeof spec === "string") return spec;
  if ("not" in spec) return `not(${describe(spec.not)})`;
  const [word, items] = "all" in spec ? ["all", spec.all] : ["any", spec.any];
  return `${word}(${items.map(describe).join(", ")})`;
}
