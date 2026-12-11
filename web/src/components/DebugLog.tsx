// Reusable redacted debug log drawer, copy-diagnostics button, and safe
// Markdown renderer for embedded setup guides (B-0002..B-0004).

import { Fragment, useState, type ReactNode } from "react";

import type { DebugEntry } from "../api.generated";
import { Button, Icon } from "./ui";

export function CopyDiagnosticsButton({
  markdown,
  label = "Copy diagnostics",
  size = "small",
}: {
  markdown: string;
  label?: string;
  size?: "small";
}) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(markdown);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_500);
    } catch {
      setCopied(false);
    }
  };
  return (
    <Button size={size} onClick={() => void copy()}>
      <Icon name={copied ? "check" : "copy"} />
      {copied ? "Copied diagnostics" : label}
    </Button>
  );
}

export function DebugLog({
  logs = [],
  markdown,
  defaultOpen = false,
}: {
  logs?: DebugEntry[];
  markdown?: string;
  defaultOpen?: boolean;
}) {
  if (logs.length === 0 && !markdown) return null;
  return (
    <div className="stack" style={{ gap: 8 }}>
      <div className="row">
        <details className="debug-details" open={defaultOpen} style={{ flex: 1 }}>
          <summary>Debug log ({logs.length})</summary>
          <div className="stack" style={{ gap: 8, marginTop: 8 }}>
            {logs.map((entry, idx) => {
              const cmd =
                entry.args && entry.args.length > 0
                  ? `${entry.program} ${entry.args.join(" ")}`
                  : entry.program;
              return (
                <div key={idx} className="debug-entry">
                  <div className="row" style={{ justifyContent: "space-between" }}>
                    <strong className="small">{entry.action}</strong>
                    <span className="small faint mono">
                      exit {entry.exit_code ?? "none"} · {entry.duration_ms} ms
                    </span>
                  </div>
                  <div className="mono small muted">$ {cmd}</div>
                  {entry.env?.map((v, i) => (
                    <div key={i} className="mono small faint">
                      {v.name}={v.redacted}
                    </div>
                  ))}
                  {entry.detail && <div className="small">{entry.detail}</div>}
                  {entry.stderr && <pre className="diagnostic-pre">{entry.stderr}</pre>}
                </div>
              );
            })}
          </div>
        </details>
        {markdown && <CopyDiagnosticsButton markdown={markdown} />}
      </div>
    </div>
  );
}

/** Renders inline `code` and **bold** safely as React nodes. */
function renderInline(text: string): ReactNode[] {
  const parts: ReactNode[] = [];
  const regex = /(`[^`]+`|\*\*[^*]+\*\*)/g;
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(text)) !== null) {
    if (match.index > last) parts.push(text.slice(last, match.index));
    const token = match[0];
    if (token.startsWith("`")) {
      parts.push(<code key={match.index}>{token.slice(1, -1)}</code>);
    } else if (token.startsWith("**")) {
      parts.push(<strong key={match.index}>{token.slice(2, -2)}</strong>);
    }
    last = match.index + token.length;
  }
  if (last < text.length) parts.push(text.slice(last));
  return parts;
}

/** Safe, dependency-free Markdown renderer for embedded setup guides. */
export function Markdown({ text }: { text: string }) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  let key = 0;

  while (i < lines.length) {
    const line = lines[i] ?? "";
    if (!line.trim()) {
      i += 1;
      continue;
    }
    if (line.trimStart().startsWith("```")) {
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !(lines[i] ?? "").trimStart().startsWith("```")) {
        codeLines.push(lines[i] ?? "");
        i += 1;
      }
      i += 1;
      blocks.push(
        <pre key={key++} className="diagnostic-pre">
          {codeLines.join("\n")}
        </pre>,
      );
      continue;
    }
    if (line.startsWith("### ")) {
      blocks.push(<h3 key={key++}>{renderInline(line.slice(4))}</h3>);
      i += 1;
      continue;
    }
    if (line.startsWith("## ")) {
      blocks.push(<h2 key={key++}>{renderInline(line.slice(3))}</h2>);
      i += 1;
      continue;
    }
    if (line.startsWith("# ")) {
      blocks.push(<h2 key={key++}>{renderInline(line.slice(2))}</h2>);
      i += 1;
      continue;
    }
    if (/^\d+\.\s+/.test(line.trimStart())) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^\d+\.\s+/.test((lines[i] ?? "").trimStart())) {
        const item = (lines[i] ?? "").trimStart().replace(/^\d+\.\s+/, "");
        items.push(<li key={items.length}>{renderInline(item)}</li>);
        i += 1;
      }
      blocks.push(
        <ol key={key++} className="md-list">
          {items}
        </ol>,
      );
      continue;
    }
    if (/^[-*]\s+/.test(line.trimStart())) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^[-*]\s+/.test((lines[i] ?? "").trimStart())) {
        const item = (lines[i] ?? "").trimStart().replace(/^[-*]\s+/, "");
        items.push(<li key={items.length}>{renderInline(item)}</li>);
        i += 1;
      }
      blocks.push(
        <ul key={key++} className="md-list">
          {items}
        </ul>,
      );
      continue;
    }
    const para: string[] = [];
    while (
      i < lines.length &&
      (lines[i] ?? "").trim() !== "" &&
      !(lines[i] ?? "").startsWith("#") &&
      !(lines[i] ?? "").trimStart().startsWith("```") &&
      !/^(\d+\.|[-*])\s+/.test((lines[i] ?? "").trimStart())
    ) {
      para.push((lines[i] ?? "").trim());
      i += 1;
    }
    blocks.push(
      <p key={key++} style={{ margin: 0 }}>
        {para.map((p, idx) => (
          <Fragment key={idx}>
            {idx > 0 && " "}
            {renderInline(p)}
          </Fragment>
        ))}
      </p>,
    );
  }

  return <div className="markdown stack" style={{ gap: 10 }}>{blocks}</div>;
}
