// Where backups go: each destination, guided Google Drive onboarding with
// embedded docs and in-flow OAuth sign-in, password choice, and editing (B-0003).

import { useEffect, useState } from "react";

import type { DestinationView, PluginTestView, SignInStatusView } from "../api.generated";
import { DebugLog, Markdown } from "../components/DebugLog";
import { PluginBlockedNotice, ShippedPluginConfirm } from "../components/PluginConsent";
import { PendingSecretFlow, SecretRefField } from "../components/SecretField";
import {
  Button,
  Chip,
  Confirm,
  Empty,
  ErrorNotice,
  Field,
  Icon,
  Notice,
  PageHead,
  Skeleton,
  type Tone,
} from "../components/ui";
import {
  useAct,
  useDestGuide,
  useDestinations,
  usePlugins,
  useSecrets,
  useStatus,
} from "../queries";
import { Link } from "../router";

const states: Record<string, { tone: Tone; text: string }> = {
  disconnected: { tone: "info", text: "Disconnected" },
  ready: { tone: "ok", text: "Ready" },
  empty: { tone: "warn", text: "No repository yet" },
  unreachable: { tone: "bad", text: "Can't be reached" },
};

function pluginName(plugin: string): string {
  return plugin === "local"
    ? "Folder"
    : plugin === "gdrive"
      ? "Google Drive"
      : plugin === "b2"
        ? "Backblaze B2"
        : plugin;
}

type PasswordMode = "device_key" | "reference";

/** In-flow Google OAuth loopback sign-in panel used in both AddDestination and EditDestination. */
function GoogleSignInFlow({
  destinationName,
  existingDestination,
  clientId,
  clientSecretRef,
  defaultStoreMode,
  vaultHint,
  onTokenReady,
}: {
  destinationName: string;
  existingDestination?: string;
  clientId: string;
  clientSecretRef: string;
  defaultStoreMode: "keychain" | "readonly";
  vaultHint: string;
  onTokenReady: (tokenRef: string) => void;
}) {
  const start = useAct();
  const poll = useAct();
  const [status, setStatus] = useState<SignInStatusView | null>(null);

  const sessionId =
    status && (status.status === "started" || status.status === "waiting")
      ? status.session_id
      : null;

  useEffect(() => {
    if (!sessionId) return;
    const timer = window.setInterval(() => {
      poll.mutate(
        { request: "dest_sign_in", action: "poll", session_id: sessionId },
        {
          onSuccess: (res) => {
            if (res.response === "sign_in_status") setStatus(res);
          },
        },
      );
    }, 500);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId]);

  const begin = () => {
    start.mutate(
      existingDestination
        ? {
            request: "dest_sign_in",
            action: "start",
            destination: existingDestination,
            client_id: null,
            client_secret: null,
          }
        : {
            request: "dest_sign_in",
            action: "start",
            destination: null,
            client_id: clientId.trim(),
            client_secret: clientSecretRef.trim(),
          },
      {
        onSuccess: (res) => {
          if (res.response === "sign_in_status") {
            setStatus(res);
            if (res.status === "started") {
              window.open(res.auth_url, "_blank", "noopener,noreferrer");
            }
          }
        },
      },
    );
  };

  const canStart = Boolean(existingDestination || (clientId.trim() && clientSecretRef.trim()));
  const destSlug = destinationName.trim() || existingDestination || "drive";

  return (
    <div className="stack" style={{ gap: 10 }}>
      <div className="row">
        <Button
          kind="primary"
          size="small"
          disabled={!canStart}
          busy={start.isPending || sessionId !== null}
          onClick={begin}
        >
          <Icon name="cloud" />
          {sessionId ? "Waiting for Google sign-in…" : "Sign in with Google"}
        </Button>
      </div>

      {start.isError && <ErrorNotice error={start.error} />}

      {status && (status.status === "started" || status.status === "waiting") && (
        <Notice title="Finish sign-in in your browser">
          If the tab did not open automatically (or you want another browser profile), open:{" "}
          <a href={status.auth_url} target="_blank" rel="noreferrer" className="mono">
            {status.auth_url}
          </a>
        </Notice>
      )}

      {status && status.status === "failed" && (
        <div className="stack" style={{ gap: 8 }}>
          <Notice tone="bad" title={status.error} />
          <DebugLog logs={status.logs} markdown={status.markdown} defaultOpen />
        </div>
      )}

      {status && status.status === "ready" && (
        <div className="stack" style={{ gap: 8 }}>
          <PendingSecretFlow
            secretId={status.secret_id}
            bytes={status.bytes}
            title="Signed in — save your Google Drive refresh token"
            suggestedKeychainName={`${destSlug}-token`}
            suggestedRefPlaceholder={`op://${vaultHint}/${destSlug}/token`}
            defaultMode={defaultStoreMode}
            onStored={onTokenReady}
          />
          <DebugLog logs={status.logs} markdown={status.markdown} />
        </div>
      )}
    </div>
  );
}

/** Adds a destination and creates its repository: here and in setup. */
export function AddDestination({
  onDone,
  onCancel,
  submit = "Add destination",
}: {
  onDone: (name: string) => void;
  onCancel?: () => void;
  submit?: string;
}) {
  const add = useAct();
  const init = useAct();
  const stage = useAct();
  const testPlugin = useAct();
  const secrets = useSecrets();
  const pluginsQuery = usePlugins();
  const [name, setName] = useState("");
  const [kind, setKind] = useState<string>("local");
  const [path, setPath] = useState("");
  const [folder, setFolder] = useState("sietch");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [importedSecret, setImportedSecret] = useState<{ id: string; bytes: number } | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [tokenVerified, setTokenVerified] = useState(false);
  const [b2Bucket, setB2Bucket] = useState("");
  const [b2Prefix, setB2Prefix] = useState("sietch");
  const [b2KeyId, setB2KeyId] = useState("");
  const [b2AppKey, setB2AppKey] = useState("");
  const [b2Test, setB2Test] = useState<PluginTestView | null>(null);
  const [customSettings, setCustomSettings] = useState<Record<string, string>>({});
  const [customTest, setCustomTest] = useState<PluginTestView | null>(null);
  const [passwordMode, setPasswordMode] = useState<PasswordMode>("device_key");
  const [password, setPassword] = useState("");
  const [generatedPassword, setGeneratedPassword] = useState<{ id: string; bytes: number } | null>(
    null,
  );
  const [added, setAdded] = useState<string | null>(null);

  const allPlugins = pluginsQuery.data?.plugins ?? [];
  const selectedPlugin = allPlugins.find((p) => p.id === kind);
  const thirdPartyStorage = allPlugins.filter(
    (p) => !p.shipped && p.kind === "storage" && p.enabled,
  );

  const guide = useDestGuide(kind, kind !== "local");
  const defaultProvider = secrets.data?.default_provider ?? "keychain";
  const defaultVault =
    secrets.data?.providers.find((p) => p.name === defaultProvider)?.vault ??
    secrets.data?.providers[0]?.vault ??
    "sietch";
  const defaultStoreMode: "keychain" | "readonly" =
    defaultProvider === "keychain" ? "keychain" : "readonly";

  const importJson = async (file: File | undefined) => {
    if (!file) return;
    setImportError(null);
    try {
      const parsed = JSON.parse(await file.text()) as {
        installed?: { client_id?: string; client_secret?: string };
        web?: { client_id?: string; client_secret?: string };
      };
      const block = parsed.installed ?? parsed.web;
      if (!block?.client_id || !block?.client_secret) {
        setImportError("That JSON file does not contain `installed.client_id` and `client_secret`.");
        return;
      }
      setClientId(block.client_id);
      stage.mutate(
        {
          request: "pending_secret",
          action: "stage",
          label: `${name.trim() || "gdrive"}-client-secret`,
          value: block.client_secret,
        },
        {
          onSuccess: (res) => {
            if (res.response === "pending_secret" && res.outcome === "staged") {
              setImportedSecret({ id: res.secret_id, bytes: res.bytes });
            }
          },
        },
      );
    } catch (err) {
      setImportError(`Could not parse OAuth JSON: ${String(err)}`);
    }
  };

  const generatePassword = () => {
    stage.mutate(
      {
        request: "pending_secret",
        action: "generate",
        label: `${name.trim() || "dest"}-password`,
      },
      {
        onSuccess: (res) => {
          if (res.response === "pending_secret" && res.outcome === "staged") {
            setGeneratedPassword({ id: res.secret_id, bytes: res.bytes });
          }
        },
      },
    );
  };

  const settings: Record<string, string> =
    kind === "local"
      ? { path }
      : kind === "gdrive"
        ? {
            folder,
            client_id: clientId.trim(),
            client_secret: clientSecret.trim(),
            ...(token.trim() ? { token: token.trim() } : {}),
          }
        : kind === "b2"
          ? {
              bucket: b2Bucket.trim(),
              prefix: b2Prefix.trim() || "sietch",
              key_id: b2KeyId.trim(),
              app_key: b2AppKey.trim(),
            }
          : Object.fromEntries(
              Object.entries(customSettings)
                .map(([k, v]) => [k, v.trim()] as [string, string])
                .filter(([, v]) => v.length > 0),
            );

  const pluginAllowed = !selectedPlugin || selectedPlugin.enabled;

  // Never allow creating a gdrive repository before a token reference is configured!
  const ready = Boolean(
    name.trim() &&
      pluginAllowed &&
      (kind === "local"
        ? path.trim()
        : kind === "gdrive"
          ? clientId.trim() && clientSecret.trim() && token.trim()
          : kind === "b2"
            ? b2Bucket.trim() && b2KeyId.trim() && b2AppKey.trim()
            : selectedPlugin
              ? selectedPlugin.fields
                  .filter((f) => f.required)
                  .every((f) => Boolean((customSettings[f.key] ?? "").trim()))
              : true),
  );

  const testB2 = () => {
    setB2Test(null);
    testPlugin.mutate(
      {
        request: "plugin_test",
        plugin: "b2",
        settings: {
          bucket: b2Bucket.trim(),
          prefix: b2Prefix.trim() || "sietch",
          key_id: b2KeyId.trim(),
          app_key: b2AppKey.trim(),
        },
      },
      {
        onSuccess: (res) => {
          if (res.response === "plugin_test") setB2Test(res);
        },
      },
    );
  };

  const testCustom = () => {
    setCustomTest(null);
    testPlugin.mutate(
      {
        request: "plugin_test",
        plugin: kind,
        settings,
      },
      {
        onSuccess: (res) => {
          if (res.response === "plugin_test") setCustomTest(res);
        },
      },
    );
  };

  const create = (destination: string) =>
    init.mutate(
      { request: "dest_init", destination, new_chunker_params: false },
      { onSuccess: () => onDone(destination) },
    );

  const submitForm = () => {
    const destination = name.trim();
    const effectivePassword =
      passwordMode === "reference" && password.trim() ? password.trim() : null;
    add.mutate(
      {
        request: "dest_add",
        destination,
        plugin: kind,
        settings,
        password: effectivePassword,
      },
      {
        onSuccess: () => {
          setAdded(destination);
          // For Google Drive, only run dest_init when a token reference is present.
          if (kind !== "gdrive" || token.trim()) {
            create(destination);
          }
        },
      },
    );
  };

  if (added) {
    return (
      <div className="form" aria-live="polite">
        {init.isPending && <Notice title={`Creating the repository in ${added}…`} />}
        {init.isError && (
          <>
            <ErrorNotice error={init.error} />
            <div className="row">
              <Button kind="primary" onClick={() => create(added)} busy={init.isPending}>
                Try again
              </Button>
              <Button onClick={() => onDone(added)}>Do it later</Button>
            </div>
          </>
        )}
      </div>
    );
  }

  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) submitForm();
      }}
    >
      <fieldset className="field">
        <legend>Where do backups go?</legend>
        <div className="choices" style={{ marginTop: 6 }}>
          <label className="choice">
            <input
              type="radio"
              name="kind"
              checked={kind === "local"}
              onChange={() => setKind("local")}
            />
            <span>
              <strong>A folder</strong>
              <br />
              <span className="small muted">A USB disk, or a network share mounted here.</span>
            </span>
          </label>
          <label className="choice">
            <input
              type="radio"
              name="kind"
              checked={kind === "gdrive"}
              onChange={() => setKind("gdrive")}
            />
            <span>
              <strong>Google Drive</strong>
              <br />
              <span className="small muted">A folder in your My Drive with your own OAuth client.</span>
            </span>
          </label>
          <label className="choice">
            <input
              type="radio"
              name="kind"
              checked={kind === "b2"}
              onChange={() => setKind("b2")}
            />
            <span>
              <strong>Backblaze B2</strong> <Chip tone="ok">Add-only</Chip>
              <br />
              <span className="small muted">
                Off-site object storage with add-only ransomware protection.
              </span>
            </span>
          </label>
          {thirdPartyStorage.map((p) => (
            <label key={p.id} className="choice">
              <input
                type="radio"
                name="kind"
                checked={kind === p.id}
                onChange={() => {
                  setKind(p.id);
                  setCustomTest(null);
                }}
              />
              <span>
                <strong>{p.name}</strong> <Chip>Plugin</Chip>
                <br />
                <span className="small muted">{p.summary}</span>
              </span>
            </label>
          ))}
        </div>
        <div className="small muted" style={{ marginTop: 6 }}>
          Need S3 or another provider?{" "}
          <Link to="/plugins">Install a storage plugin…</Link>
        </div>
      </fieldset>

      {selectedPlugin && selectedPlugin.shipped && (
        <ShippedPluginConfirm plugin={selectedPlugin} />
      )}
      {selectedPlugin && !selectedPlugin.shipped && (
        <PluginBlockedNotice plugin={selectedPlugin} />
      )}

      <Field label="Name" hint="How plans refer to it: usb, nas, drive, b2.">
        {(id) => (
          <input
            id={id}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={kind === "local" ? "usb" : kind === "gdrive" ? "drive" : kind}
          />
        )}
      </Field>

      {kind === "local" ? (
        <Field
          label="Folder"
          hint="Its parent folder must exist; for a USB disk, plug it in first."
        >
          {(id) => (
            <input
              id={id}
              value={path}
              onChange={(e) => setPath(e.target.value)}
              placeholder="/run/media/me/usb/sietch"
            />
          )}
        </Field>
      ) : kind === "b2" ? (
        <div className="stack">
          <details className="guide-details">
            <summary>Backblaze B2 add-only setup guide (docs/backblaze-b2.md)</summary>
            <div className="card-body" style={{ paddingLeft: 0, paddingRight: 0 }}>
              {guide.data ? (
                <Markdown text={guide.data.markdown} />
              ) : guide.isError ? (
                <ErrorNotice error={guide.error} />
              ) : (
                <Skeleton lines={3} />
              )}
            </div>
          </details>

          <Field
            label="Bucket name"
            hint="Private B2 bucket with a lifecycle rule retaining hidden versions."
          >
            {(id) => (
              <input
                id={id}
                value={b2Bucket}
                onChange={(e) => setB2Bucket(e.target.value)}
                placeholder="my-sietch-backups"
              />
            )}
          </Field>

          <Field label="Folder prefix" hint="Optional prefix inside the bucket (defaults to sietch).">
            {(id) => (
              <input
                id={id}
                value={b2Prefix}
                onChange={(e) => setB2Prefix(e.target.value)}
                placeholder="sietch"
              />
            )}
          </Field>

          <Field
            label="Application key ID"
            hint="Create a per-device application key without deleteFiles capability."
          >
            {(id) => (
              <input
                id={id}
                className="mono"
                value={b2KeyId}
                onChange={(e) => setB2KeyId(e.target.value)}
                placeholder="005a1b2c3d4e5f0000000001"
              />
            )}
          </Field>

          <SecretRefField
            label="Application key"
            hint="Secret reference (`keychain://...` or `op://...`) to the B2 application key."
            value={b2AppKey}
            onChange={setB2AppKey}
            placeholder={`keychain://${name.trim() || "b2"}-app-key`}
          />

          <div className="row">
            <Button
              size="small"
              disabled={!b2Bucket.trim() || !b2KeyId.trim() || !b2AppKey.trim() || !pluginAllowed}
              busy={testPlugin.isPending}
              onClick={testB2}
            >
              <Icon name="activity" />
              Test Backblaze B2 &amp; check add-only protection
            </Button>
          </div>
          {testPlugin.isError && <ErrorNotice error={testPlugin.error} />}
          {b2Test && (
            <div className="stack" style={{ gap: 8 }}>
              {b2Test.ok ? (
                b2Test.add_only === true ? (
                  <Notice title="Add-only (protected against ransomware)">
                    <Chip tone="ok">Add-only</Chip> {b2Test.summary}
                  </Notice>
                ) : (
                  <Notice
                    tone="warn"
                    title={b2Test.warning ?? "This B2 key can permanently delete backups"}
                  >
                    {b2Test.summary} (Non-blocking — you can still continue, or swap to an add-only
                    key without <code>deleteFiles</code>.)
                  </Notice>
                )
              ) : (
                <Notice tone="bad" title={b2Test.summary}>
                  {b2Test.capability_denied && <div>{b2Test.capability_denied}</div>}
                </Notice>
              )}
              <DebugLog logs={b2Test.logs} markdown={b2Test.markdown} defaultOpen={!b2Test.ok} />
            </div>
          )}
        </div>
      ) : kind === "gdrive" ? (
        <div className="stack">
          <details className="guide-details">
            <summary>Google Drive setup guide (docs/google-drive.md)</summary>
            <div className="card-body" style={{ paddingLeft: 0, paddingRight: 0 }}>
              {guide.data ? (
                <Markdown text={guide.data.markdown} />
              ) : guide.isError ? (
                <ErrorNotice error={guide.error} />
              ) : (
                <Skeleton lines={3} />
              )}
            </div>
          </details>

          <div className="row">
            <label className="btn" data-size="small" style={{ cursor: "pointer" }}>
              <Icon name="file" />
              Import client_secret_*.json
              <input
                type="file"
                accept=".json,application/json"
                style={{ display: "none" }}
                onChange={(e) => void importJson(e.target.files?.[0])}
              />
            </label>
            <span className="small muted">
              Pre-fills Client ID and lets you seal or copy-verify the client secret.
            </span>
          </div>
          {importError && <Notice tone="bad" title={importError} />}

          {importedSecret && (
            <PendingSecretFlow
              secretId={importedSecret.id}
              bytes={importedSecret.bytes}
              title="Imported Google OAuth client secret"
              suggestedKeychainName={`${name.trim() || "gdrive"}-client-secret`}
              suggestedRefPlaceholder={`op://${defaultVault}/google-drive/client-secret`}
              defaultMode={defaultStoreMode}
              onStored={(ref) => {
                setClientSecret(ref);
                setImportedSecret(null);
              }}
            />
          )}

          <Field label="Folder in My Drive">
            {(id) => <input id={id} value={folder} onChange={(e) => setFolder(e.target.value)} />}
          </Field>

          <Field label="Client ID">
            {(id) => (
              <input
                id={id}
                className="mono"
                value={clientId}
                onChange={(e) => setClientId(e.target.value)}
                placeholder="1234-abc.apps.googleusercontent.com"
              />
            )}
          </Field>

          <SecretRefField
            label="Client secret"
            hint="A secret reference from any configured provider (never plaintext)."
            value={clientSecret}
            onChange={setClientSecret}
            placeholder={`op://${defaultVault}/google-drive/client-secret`}
          />

          <div className="card" style={{ background: "var(--surface-2)" }}>
            <div className="card-body stack" style={{ gap: 10 }}>
              <strong>Google Drive sign-in</strong>
              <p className="small muted" style={{ margin: 0 }}>
                Sign in directly here, or paste an existing refresh token reference below and verify
                it before creating the repository.
              </p>
              <GoogleSignInFlow
                destinationName={name}
                clientId={clientId}
                clientSecretRef={clientSecret}
                defaultStoreMode={defaultStoreMode}
                vaultHint={defaultVault}
                onTokenReady={(ref) => {
                  setToken(ref);
                  setTokenVerified(true);
                }}
              />
              <SecretRefField
                label="Refresh token reference"
                hint="Required before creating the repository. Verify with Test or sign in above."
                value={token}
                onChange={setToken}
                placeholder={`keychain://${name.trim() || "drive"}-token or op://${defaultVault}/google-drive/token`}
                onVerified={setTokenVerified}
              />
              {tokenVerified && <Chip tone="ok">Token reference ready</Chip>}
            </div>
          </div>
        </div>
      ) : (
        <div className="stack">
          <details className="guide-details">
            <summary>{selectedPlugin?.name ?? kind} setup guide</summary>
            <div className="card-body" style={{ paddingLeft: 0, paddingRight: 0 }}>
              {guide.data ? (
                <Markdown text={guide.data.markdown} />
              ) : guide.isError ? (
                <ErrorNotice error={guide.error} />
              ) : (
                <Skeleton lines={3} />
              )}
            </div>
          </details>
          {(selectedPlugin?.fields ?? []).map((f) =>
            f.secret ? (
              <SecretRefField
                key={f.key}
                label={f.label}
                hint={f.hint ?? undefined}
                value={customSettings[f.key] ?? ""}
                onChange={(val) => setCustomSettings((prev) => ({ ...prev, [f.key]: val }))}
                placeholder={f.placeholder ?? undefined}
              />
            ) : (
              <Field key={f.key} label={f.label} hint={f.hint ?? undefined}>
                {(id) => (
                  <input
                    id={id}
                    value={customSettings[f.key] ?? f.default_value ?? ""}
                    onChange={(e) =>
                      setCustomSettings((prev) => ({ ...prev, [f.key]: e.target.value }))
                    }
                    placeholder={f.placeholder ?? undefined}
                  />
                )}
              </Field>
            ),
          )}
          <div className="row">
            <Button
              size="small"
              disabled={!pluginAllowed}
              busy={testPlugin.isPending}
              onClick={testCustom}
            >
              <Icon name="activity" />
              Test {selectedPlugin?.name ?? kind}
            </Button>
          </div>
          {customTest && (
            <div className="stack" style={{ gap: 8 }}>
              <Notice tone={customTest.ok ? undefined : "bad"} title={customTest.summary} />
              <DebugLog
                logs={customTest.logs}
                markdown={customTest.markdown}
                defaultOpen={!customTest.ok}
              />
            </div>
          )}
        </div>
      )}

      <fieldset className="field">
        <legend>Repository password</legend>
        <div className="choices" style={{ marginTop: 6 }}>
          <label className="choice">
            <input
              type="radio"
              name="passwordMode"
              checked={passwordMode === "device_key"}
              onChange={() => setPasswordMode("device_key")}
            />
            <span>
              <strong>Derive from this computer&apos;s device.key</strong>
              <br />
              <span className="small muted">
                Automatic, kept only on this computer. Shown in the Recovery summary.
              </span>
            </span>
          </label>
          <label className="choice">
            <input
              type="radio"
              name="passwordMode"
              checked={passwordMode === "reference"}
              onChange={() => setPasswordMode("reference")}
            />
            <span>
              <strong>Store in a secret provider / password manager</strong>
              <br />
              <span className="small muted">
                Use an existing reference or generate a strong random password.
              </span>
            </span>
          </label>
        </div>
      </fieldset>

      {passwordMode === "reference" && (
        <div className="stack" style={{ gap: 10 }}>
          <div className="row">
            <Button size="small" busy={stage.isPending} onClick={generatePassword}>
              <Icon name="key" />
              Generate strong password
            </Button>
          </div>
          {generatedPassword && (
            <PendingSecretFlow
              secretId={generatedPassword.id}
              bytes={generatedPassword.bytes}
              title="Generated strong repository password"
              suggestedKeychainName={`${name.trim() || "dest"}-password`}
              suggestedRefPlaceholder={`op://${defaultVault}/${name.trim() || "dest"}/password`}
              defaultMode={defaultStoreMode}
              onStored={(ref) => {
                setPassword(ref);
                setGeneratedPassword(null);
              }}
            />
          )}
          <SecretRefField
            label="Password reference"
            hint="A secret reference (never the plaintext password)."
            value={password}
            onChange={setPassword}
            placeholder={`op://${defaultVault}/${name.trim() || "usb"}/password`}
          />
        </div>
      )}

      {add.isError && <ErrorNotice error={add.error} />}
      <div className="row">
        <Button kind="primary" type="submit" disabled={!ready} busy={add.isPending}>
          {submit}
        </Button>
        {onCancel && <Button onClick={onCancel}>Cancel</Button>}
      </div>
    </form>
  );
}

function DestinationCard({ dest, plans }: { dest: DestinationView; plans: string[] }) {
  const act = useAct();
  const secrets = useSecrets();
  const [asking, setAsking] = useState(false);
  const [editing, setEditing] = useState(false);
  const [token, setToken] = useState(String(dest.settings.token ?? ""));
  const [clientSecret, setClientSecret] = useState(String(dest.settings.client_secret ?? ""));
  const [password, setPassword] = useState("");
  const state = states[dest.state] ?? { tone: "bad" as Tone, text: dest.state };
  const defaultProvider = secrets.data?.default_provider ?? "keychain";
  const defaultVault = secrets.data?.providers[0]?.vault ?? "sietch";

  const saveEdit = (e: React.FormEvent) => {
    e.preventDefault();
    const settings: Record<string, string> = {};
    if (dest.plugin === "gdrive") {
      if (clientSecret.trim()) settings.client_secret = clientSecret.trim();
      if (token.trim()) settings.token = token.trim();
    }
    act.mutate(
      {
        request: "dest_set",
        destination: dest.name,
        settings,
        password: password.trim()
          ? { mode: "set", reference: password.trim() }
          : { mode: "keep" },
      },
      { onSuccess: () => setEditing(false) },
    );
  };

  return (
    <section className="card" aria-label={dest.name} data-testid={`dest-${dest.name}`}>
      <div className="card-head">
        <Icon name={dest.plugin === "local" ? "drive" : "cloud"} />
        <h2>{dest.name}</h2>
        <Chip>{pluginName(dest.plugin)}</Chip>
        {dest.add_only === true && (
          <Chip tone="ok">Add-only (protected against ransomware)</Chip>
        )}
        <span className="spacer" />
        <Chip tone={state.tone}>{state.text}</Chip>
      </div>
      <div className="card-body stack" style={{ gap: 12 }}>
        <dl className="facts">
          <dt>Where</dt>
          <dd className="mono">{dest.location}</dd>
          <dt>Plans</dt>
          <dd>{plans.length ? plans.join(", ") : <span className="faint">none</span>}</dd>
        </dl>
        {dest.add_only_warning && (
          <Notice tone="warn" title={dest.add_only_warning} />
        )}
        {dest.problem && (
          <Notice tone={dest.state === "unreachable" ? "bad" : "warn"} title={dest.problem} />
        )}
        {editing && (
          <form className="form" onSubmit={saveEdit}>
            {dest.plugin === "gdrive" && (
              <>
                <GoogleSignInFlow
                  destinationName={dest.name}
                  existingDestination={dest.name}
                  clientId={String(dest.settings.client_id ?? "")}
                  clientSecretRef={clientSecret}
                  defaultStoreMode={defaultProvider === "keychain" ? "keychain" : "readonly"}
                  vaultHint={defaultVault}
                  onTokenReady={(ref) => setToken(ref)}
                />
                <SecretRefField
                  label="Client secret reference"
                  value={clientSecret}
                  onChange={setClientSecret}
                />
                <SecretRefField
                  label="Refresh token reference"
                  value={token}
                  onChange={setToken}
                />
              </>
            )}
            <SecretRefField
              label="Update repository password reference (optional)"
              value={password}
              onChange={setPassword}
              placeholder="Leave blank to keep existing"
            />
            <div className="row">
              <Button kind="primary" size="small" type="submit" busy={act.isPending}>
                Save changes
              </Button>
              <Button size="small" onClick={() => setEditing(false)}>
                Cancel
              </Button>
            </div>
          </form>
        )}
        {act.isError && <ErrorNotice error={act.error} />}
        <div className="row">
          {dest.state === "empty" && (
            <Button
              kind="primary"
              size="small"
              busy={act.isPending}
              onClick={() =>
                act.mutate({
                  request: "dest_init",
                  destination: dest.name,
                  new_chunker_params: false,
                })
              }
            >
              Create repository
            </Button>
          )}
          <Button size="small" onClick={() => setEditing((v) => !v)}>
            {editing ? "Close edit" : dest.plugin === "gdrive" ? "Edit / Sign in" : "Edit"}
          </Button>
          <span className="spacer" />
          <Button kind="danger" size="small" onClick={() => setAsking(true)}>
            Remove
          </Button>
        </div>
      </div>
      <Confirm
        open={asking}
        title={`Remove ${dest.name}?`}
        confirm="Remove"
        danger
        busy={act.isPending}
        onCancel={() => setAsking(false)}
        onConfirm={() =>
          act.mutate(
            { request: "dest_remove", destination: dest.name },
            { onSettled: () => setAsking(false) },
          )
        }
      >
        <p>
          It goes from this computer&apos;s config. Its backups stay where they are, readable with
          sietch or restic. A destination a plan still uses can&apos;t be removed.
        </p>
      </Confirm>
    </section>
  );
}

export function Destinations() {
  const destinations = useDestinations();
  const status = useStatus(null);
  const [adding, setAdding] = useState(false);
  const list = destinations.data?.destinations ?? [];
  const plansFor = (name: string) =>
    status.data?.plans.filter((p) => p.destination === name).map((p) => p.plan) ?? [];
  return (
    <>
      <PageHead
        title="Destinations"
        actions={
          !adding && (
            <Button kind="primary" onClick={() => setAdding(true)}>
              <Icon name="plus" />
              Add destination
            </Button>
          )
        }
      >
        Where this computer&apos;s backups go. Each holds a repository of this computer&apos;s own.
      </PageHead>
      <div className="stack">
        {adding && (
          <section className="card" aria-label="Add a destination">
            <div className="card-head">
              <h2>Add a destination</h2>
            </div>
            <div className="card-body">
              <AddDestination onDone={() => setAdding(false)} onCancel={() => setAdding(false)} />
            </div>
          </section>
        )}
        {destinations.isPending && (
          <div className="grid">
            <Skeleton lines={2} />
            <Skeleton lines={2} />
          </div>
        )}
        {destinations.isError && (
          <ErrorNotice error={destinations.error} retry={() => void destinations.refetch()} />
        )}
        {destinations.data && list.length === 0 && !adding && (
          <div className="card">
            <Empty
              icon="drive"
              title="No destinations yet"
              action={
                <Button kind="primary" onClick={() => setAdding(true)}>
                  Add a destination
                </Button>
              }
            >
              A destination is a USB disk, a network share or Google Drive. Keep backups in at
              least two places.
            </Empty>
          </div>
        )}
        {list.length > 0 && (
          <div className="grid">
            {list.map((dest) => (
              <DestinationCard key={dest.name} dest={dest} plans={plansFor(dest.name)} />
            ))}
          </div>
        )}
      </div>
    </>
  );
}
