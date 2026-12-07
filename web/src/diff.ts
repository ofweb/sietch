// Line differences between two versions of a config file, for the review
// before saving. Config files are short, so the plain longest common
// subsequence is fast enough.

export type DiffLine = { kind: "same" | "added" | "removed"; text: string };

export function diffLines(before: string, after: string): DiffLine[] {
  const a = before.split("\n");
  const b = after.split("\n");
  if (a.at(-1) === "") a.pop();
  if (b.at(-1) === "") b.pop();
  // common[i][j]: the longest common run of a[i..] and b[j..].
  const common = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      common[i]![j] =
        a[i] === b[j]
          ? common[i + 1]![j + 1]! + 1
          : Math.max(common[i + 1]![j]!, common[i]![j + 1]!);
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      out.push({ kind: "same", text: a[i]! });
      i++;
      j++;
    } else if (i < a.length && (j === b.length || common[i + 1]![j]! >= common[i]![j + 1]!)) {
      // Removed lines come before the ones that replace them.
      out.push({ kind: "removed", text: a[i]! });
      i++;
    } else {
      out.push({ kind: "added", text: b[j]! });
      j++;
    }
  }
  return out;
}

export type Hunk = DiffLine | { kind: "skipped"; lines: number };

/** The changed lines with `context` unchanged lines around each. */
export function hunks(lines: DiffLine[], context = 2): Hunk[] {
  const near = lines.map((_, idx) =>
    lines
      .slice(Math.max(0, idx - context), idx + context + 1)
      .some((line) => line.kind !== "same"),
  );
  const out: Hunk[] = [];
  let skipped = 0;
  lines.forEach((line, idx) => {
    if (near[idx]) {
      if (skipped) out.push({ kind: "skipped", lines: skipped });
      skipped = 0;
      out.push(line);
    } else {
      skipped++;
    }
  });
  if (skipped) out.push({ kind: "skipped", lines: skipped });
  return out;
}
