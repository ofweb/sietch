// Reusable secret-reference input with live daemon testing, plus the
// writable-save / read-only copy-and-exact-match verification flow (B-0003).

import { useState } from "react";

import type { PendingSecretResult, SecretTestView } from "../api.generated";
import { useAct } from "../queries";
import { DebugLog } from "./DebugLog";
import { Button, Chip, ErrorNotice, Field, Icon, Notice } from "./ui";

/** Input for a secret reference (`op://…`, `keychain://…`, `env://…`) with a
 * live Test button backed by `Request::SecretTest`. */
export function SecretRefField({
  label,
  hint,
  value,
  onChange,
  placeholder,
  onVerified,
}: {
  label: string;
  hint?: string;
  value: string;
  onChange: (next: string) => void;
  placeholder?: string;
  onVerified?: (ok: boolean) => void;
}) {
  const act = useAct();
  const [result, setResult] = useState<SecretTestView | null>(null);

  const test = () => {
    if (!value.trim()) return;
    act.mutate(
      { request: "secret_test", reference: value.trim() },
      {
        onSuccess: (res) => {
          if (res.response === "secret_test") {
            setResult(res);
            onVerified?.(res.status === "resolved");
          }
        },
        onError: () => onVerified?.(false),
      },
    );
  };

  return (
    <div className="stack" style={{ gap: 6 }}>
      <Field label={label} hint={hint}>
        {(id) => (
          <div className="row">
            <input
              id={id}
              className="mono"
              style={{ flex: "1 1 240px" }}
              value={value}
              onChange={(e) => {
                onChange(e.target.value);
                setResult(null);
                onVerified?.(false);
              }}
              placeholder={placeholder}
            />
            <Button
              size="small"
              busy={act.isPending}
              disabled={!value.trim()}
              onClick={test}
            >
              Test
            </Button>
          </div>
        )}
      </Field>
      {act.isError && <ErrorNotice error={act.error} />}
      {result && (
        <div className="stack" style={{ gap: 6 }}>
          {result.status === "resolved" ? (
            <div className="row">
              <Chip tone="ok">
                Resolved ({result.bytes} bytes · {result.duration_ms} ms)
              </Chip>
            </div>
          ) : (
            <Notice tone="bad" title={result.error || "Could not resolve secret reference"} />
          )}
          <DebugLog
            logs={result.logs}
            markdown={result.markdown}
            defaultOpen={result.status !== "resolved"}
          />
        </div>
      )}
    </div>
  );
}

/** Handles storing a short-lived in-memory secret (`secretId`, 10 min TTL)
 * into either a writable store (`keychain://<suggestedName>`) in one click,
 * or a read-only password manager via one-time masked Copy + exact-match verify. */
export function PendingSecretFlow({
  secretId,
  bytes,
  title,
  suggestedKeychainName,
  suggestedRefPlaceholder,
  defaultMode = "keychain",
  onStored,
}: {
  secretId: string;
  bytes: number;
  title: string;
  suggestedKeychainName: string;
  suggestedRefPlaceholder: string;
  defaultMode?: "keychain" | "readonly";
  onStored: (reference: string) => void;
}) {
  const act = useAct();
  const [mode, setMode] = useState<"keychain" | "readonly">(defaultMode);
  const [credName, setCredName] = useState(suggestedKeychainName);
  const [copied, setCopied] = useState(false);
  const [revealedValue, setRevealedValue] = useState<string | null>(null);
  const [readonlyRef, setReadonlyRef] = useState("");
  const [verifyResult, setVerifyResult] = useState<
    Extract<PendingSecretResult, { outcome: "verified" }> | null
  >(null);
  const [savedResult, setSavedResult] = useState<
    Extract<PendingSecretResult, { outcome: "saved" }> | null
  >(null);

  const saveWritable = () => {
    act.mutate(
      {
        request: "pending_secret",
        action: "save",
        secret_id: secretId,
        name: credName.trim() || suggestedKeychainName,
      },
      {
        onSuccess: (res) => {
          if (res.response === "pending_secret" && res.outcome === "saved") {
            setSavedResult(res);
            onStored(res.reference);
          }
        },
      },
    );
  };

  const copyOnce = () => {
    const finishCopy = async (val: string) => {
      try {
        await navigator.clipboard.writeText(val);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 2_500);
      } catch {
        setCopied(false);
      }
    };
    if (revealedValue !== null) {
      void finishCopy(revealedValue);
      return;
    }
    act.mutate(
      { request: "pending_secret", action: "reveal", secret_id: secretId },
      {
        onSuccess: (res) => {
          if (res.response === "pending_secret" && res.outcome === "revealed") {
            setRevealedValue(res.value);
            void finishCopy(res.value);
          }
        },
      },
    );
  };

  const verifyMatch = () => {
    if (!readonlyRef.trim()) return;
    act.mutate(
      {
        request: "pending_secret",
        action: "verify",
        secret_id: secretId,
        reference: readonlyRef.trim(),
      },
      {
        onSuccess: (res) => {
          if (res.response === "pending_secret" && res.outcome === "verified") {
            setVerifyResult(res);
            if (res.matched) {
              setRevealedValue(null);
              onStored(res.reference);
            }
          }
        },
      },
    );
  };

  if (savedResult) {
    return (
      <div className="stack" style={{ gap: 8 }}>
        <Notice title={`Saved to ${savedResult.reference} (${savedResult.bytes} bytes)`}>
          In-memory copy wiped; only the reference will be written to config.
        </Notice>
        <DebugLog logs={savedResult.logs} markdown={savedResult.markdown} />
      </div>
    );
  }

  return (
    <div className="card" style={{ background: "var(--surface-2)" }}>
      <div className="card-body stack" style={{ gap: 10 }}>
        <div className="row" style={{ justifyContent: "space-between" }}>
          <strong>{title}</strong>
          <Chip tone="info">{bytes} bytes · held in memory (10m max)</Chip>
        </div>

        <div className="row">
          <Button
            size="small"
            kind={mode === "keychain" ? "primary" : undefined}
            onClick={() => setMode("keychain")}
          >
            Save to this computer&apos;s credential store
          </Button>
          <Button
            size="small"
            kind={mode === "readonly" ? "primary" : undefined}
            onClick={() => setMode("readonly")}
          >
            Copy to read-only password manager &amp; verify
          </Button>
        </div>

        {mode === "keychain" ? (
          <div className="row">
            <input
              className="mono"
              aria-label="Credential name"
              value={credName}
              onChange={(e) => setCredName(e.target.value)}
              style={{ flex: "1 1 200px" }}
            />
            <Button kind="primary" size="small" busy={act.isPending} onClick={saveWritable}>
              Save &amp; seal
            </Button>
          </div>
        ) : (
          <div className="stack" style={{ gap: 8 }}>
            <div className="row">
              <input
                type="password"
                readOnly
                aria-label="Masked temporary secret"
                value={revealedValue ? "••••••••••••••••••••••••" : "••••••••••••••••"}
                style={{ flex: "1 1 180px" }}
              />
              <Button size="small" busy={act.isPending} onClick={copyOnce}>
                <Icon name={copied ? "check" : "copy"} />
                {copied ? "Copied" : "Copy value"}
              </Button>
            </div>
            <div className="row">
              <input
                className="mono"
                aria-label="Secret reference to verify"
                style={{ flex: "1 1 240px" }}
                value={readonlyRef}
                onChange={(e) => setReadonlyRef(e.target.value)}
                placeholder={suggestedRefPlaceholder}
              />
              <Button
                kind="primary"
                size="small"
                busy={act.isPending}
                disabled={!readonlyRef.trim()}
                onClick={verifyMatch}
              >
                Verify exact match
              </Button>
            </div>
            {verifyResult && (
              <div className="stack" style={{ gap: 6 }}>
                {verifyResult.matched ? (
                  <Notice title={`Exact match verified (${verifyResult.resolved_bytes} bytes)`}>
                    In-memory copy cleared.
                  </Notice>
                ) : (
                  <Notice tone="bad" title={verifyResult.error ?? "Secret did not match"} />
                )}
                <DebugLog
                  logs={verifyResult.logs}
                  markdown={verifyResult.markdown}
                  defaultOpen={!verifyResult.matched}
                />
              </div>
            )}
          </div>
        )}

        {act.isError && <ErrorNotice error={act.error} />}
      </div>
    </div>
  );
}
