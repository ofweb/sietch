// Native OS credential store, password-manager onboarding, live health checks,
// and secret reference testing (B-0002).

import { useState } from "react";

import type {
  CredsStatus,
  SecretHealthView,
  SecretProviderView,
  SecretTestView,
  SecretsView,
} from "../api.generated";
import { DebugLog, Markdown } from "../components/DebugLog";
import {
  Button,
  Chip,
  Confirm,
  ErrorNotice,
  Field,
  Icon,
  Notice,
  PageHead,
  Skeleton,
  type Tone,
} from "../components/ui";
import { useAct, usePlugins, useSecrets } from "../queries";
import { Link } from "../router";

function credsTone(status: CredsStatus): Tone {
  return status === "unavailable" ? "warn" : "ok";
}

function credsLabel(status: CredsStatus): string {
  switch (status) {
    case "tpm2_and_host":
      return "TPM2 + host";
    case "host_key_only":
      return "Host-key only";
    case "unavailable":
      return "Unavailable";
  }
}

/** Reusable 1Password configuration form used both on `/secrets` and `/setup` Step 1. */
export function OnePasswordSetup({
  view,
  existing,
  onSaved,
  submitLabel = "Save 1Password",
}: {
  view: SecretsView;
  existing?: SecretProviderView;
  onSaved?: (provider: string) => void;
  submitLabel?: string;
}) {
  const act = useAct();
  const [name, setName] = useState(existing?.name ?? "1password");
  const [token, setToken] = useState("");
  const [vault, setVault] = useState(existing?.vault ?? "sietch");
  const [writable, setWritable] = useState(existing?.writable ?? false);
  const [makeDefault, setMakeDefault] = useState(true);
  const [health, setHealth] = useState<SecretHealthView | null>(null);
  const [testing, setTesting] = useState(false);

  const save = (e: React.FormEvent) => {
    e.preventDefault();
    act.mutate(
      {
        request: "secret_setup",
        name: name.trim() || "1password",
        kind: "1password",
        token: token.trim() ? token.trim() : null,
        token_ref: null,
        vault: vault.trim() || null,
        writable,
        make_default: makeDefault,
      },
      {
        onSuccess: (res) => {
          setToken("");
          if (res.response === "secret_setup_result") {
            onSaved?.(res.provider);
          }
        },
      },
    );
  };

  const testConnection = () => {
    setTesting(true);
    act.mutate(
      { request: "secret_health", provider: name.trim() || "1password" },
      {
        onSuccess: (res) => {
          setTesting(false);
          if (res.response === "secret_health") setHealth(res);
        },
        onError: () => setTesting(false),
      },
    );
  };

  return (
    <div className="stack">
      <details className="guide-details">
        <summary>1Password setup guide (dedicated vault &amp; read-only service account)</summary>
        <div className="card-body" style={{ paddingLeft: 0, paddingRight: 0 }}>
          <Markdown text={view.one_password_guide} />
        </div>
      </details>

      <div className="row">
        <span className="small muted">1Password CLI on daemon PATH:</span>
        {view.one_password_cli.found ? (
          <Chip tone="ok">
            {view.one_password_cli.path}
            {view.one_password_cli.version ? ` (${view.one_password_cli.version})` : ""}
          </Chip>
        ) : (
          <Chip tone="warn">op not found on daemon PATH</Chip>
        )}
      </div>

      <form className="form" onSubmit={save}>
        {!existing && (
          <Field
            label="Provider name"
            hint="Use `1password` (or another name like `1password-work` if connecting more than one)."
          >
            {(id) => <input id={id} value={name} onChange={(e) => setName(e.target.value)} />}
          </Field>
        )}
        <Field
          label={existing ? "Replace service account token" : "Service account token"}
          hint={
            existing?.has_token
              ? `Currently sealed as ${existing.token_ref}. Leave blank to keep it, or paste a new ops_… token to replace it.`
              : "Leave blank to try an authorized 1Password CLI session. For unattended access, paste a read-only service account token. Sietch seals it on this computer."
          }
        >
          {(id) => (
            <input
              id={id}
              type="password"
              autoComplete="off"
              value={token}
              onChange={(e) => setToken(e.target.value)}
              placeholder="ops_…"
            />
          )}
        </Field>
        <Field label="Default vault" hint="Used for secret reference suggestions (for example op://sietch/…).">
          {(id) => <input id={id} value={vault} onChange={(e) => setVault(e.target.value)} />}
        </Field>
        <label className="check-row">
          <input
            type="checkbox"
            checked={writable}
            onChange={(e) => setWritable(e.target.checked)}
          />
          <span>
            Allow sietch to save newly generated secrets to this vault (read-only by default)
          </span>
        </label>
        <label className="check-row">
          <input
            type="checkbox"
            checked={makeDefault}
            onChange={(e) => setMakeDefault(e.target.checked)}
          />
          <span>Use as the default secret store for new destinations</span>
        </label>

        {act.isError && <ErrorNotice error={act.error} />}

        <div className="row">
          <Button
            kind="primary"
            type="submit"
            busy={act.isPending && !testing}
            disabled={!existing && !token.trim() && !view.one_password_cli.found}
          >
            {submitLabel}
          </Button>
          {existing && (
            <Button onClick={testConnection} busy={testing}>
              Test connection
            </Button>
          )}
        </div>
      </form>

      {health && (
        <div className="stack" style={{ gap: 10 }}>
          <Notice tone={health.status === "connected" ? undefined : "bad"} title={health.summary}>
            {health.status === "connected" && health.vaults.length > 0 && (
              <div className="row" style={{ marginTop: 6 }}>
                <span className="small">Accessible vaults:</span>
                {health.vaults.map((v) => (
                  <Button
                    key={v.id || v.name}
                    size="small"
                    onClick={() => setVault(v.name)}
                  >
                    {v.name}
                  </Button>
                ))}
              </div>
            )}
          </Notice>
          <DebugLog
            logs={health.logs}
            markdown={health.markdown}
            defaultOpen={health.status !== "connected"}
          />
        </div>
      )}
    </div>
  );
}

/** Reusable live secret reference tester (never displays secret values). */
export function SecretReferenceTester({ initialRef = "" }: { initialRef?: string }) {
  const act = useAct();
  const [reference, setReference] = useState(initialRef);
  const [result, setResult] = useState<SecretTestView | null>(null);

  const test = (e: React.FormEvent) => {
    e.preventDefault();
    if (!reference.trim()) return;
    act.mutate(
      { request: "secret_test", reference: reference.trim() },
      {
        onSuccess: (res) => {
          if (res.response === "secret_test") setResult(res);
        },
      },
    );
  };

  return (
    <div className="stack">
      <form className="row" onSubmit={test}>
        <input
          className="mono"
          aria-label="Secret reference"
          style={{ flex: "1 1 280px" }}
          value={reference}
          onChange={(e) => setReference(e.target.value)}
          placeholder="op://sietch/google-drive/client-secret or keychain://…"
        />
        <Button kind="primary" type="submit" busy={act.isPending} disabled={!reference.trim()}>
          Test reference
        </Button>
      </form>
      {act.isError && <ErrorNotice error={act.error} />}
      {result && (
        <div className="stack" style={{ gap: 8 }}>
          {result.status === "resolved" ? (
            <div className="row">
              <Chip tone="ok">
                Resolved ({result.bytes} bytes · {result.duration_ms} ms)
              </Chip>
              <span className="small muted">
                Verified through the daemon; secret value is never displayed.
              </span>
            </div>
          ) : (
            <Notice tone="bad" title={result.error} />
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

export function Secrets() {
  const secrets = useSecrets();
  const act = useAct();
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [removing, setRemoving] = useState<{ name: string; credential: boolean } | null>(null);
  const [healthByProvider, setHealthByProvider] = useState<Record<string, SecretHealthView>>({});
  const [testingProvider, setTestingProvider] = useState<string | null>(null);

  if (secrets.isPending) {
    return (
      <>
        <PageHead title="Secrets">
          Configure this computer&apos;s credential store and password managers.
        </PageHead>
        <Skeleton lines={5} />
      </>
    );
  }

  if (secrets.isError) {
    return (
      <>
        <PageHead title="Secrets">
          Configure this computer&apos;s credential store and password managers.
        </PageHead>
        <ErrorNotice error={secrets.error} retry={() => void secrets.refetch()} />
      </>
    );
  }

  const data = secrets.data;

  const runHealth = (provider: string) => {
    setTestingProvider(provider);
    act.mutate(
      { request: "secret_health", provider },
      {
        onSuccess: (res) => {
          setTestingProvider(null);
          if (res.response === "secret_health") {
            setHealthByProvider((prev) => ({ ...prev, [provider]: res }));
          }
        },
        onError: () => setTestingProvider(null),
      },
    );
  };

  const setDefault = (provider: string) => {
    act.mutate({ request: "secret_default", provider });
  };

  return (
    <div className="stack">
      <PageHead
        title="Secrets"
        actions={
          <Button kind="primary" onClick={() => setAdding((v) => !v)}>
            <Icon name="plus" />
            {adding ? "Close" : "Add 1Password"}
          </Button>
        }
      >
        Choose where backup passwords and cloud credentials live. Secret values are never stored in
        config or shown in logs.
      </PageHead>

      {data.keychain.status === "unavailable" && (
        <Notice tone="warn" title="This computer's credential store is unavailable">
          {data.keychain.detail}
          {data.keychain.stderr && (
            <pre className="diagnostic-pre">{data.keychain.stderr}</pre>
          )}
        </Notice>
      )}

      <section className="card" aria-label="This computer's credential store">
        <div className="card-head">
          <Icon name="key" />
          <h2>This computer&apos;s credential store</h2>
          <span className="spacer" />
          {data.default_provider === "keychain" && <Chip tone="accent">Default</Chip>}
          <Chip tone={credsTone(data.keychain.status)}>{credsLabel(data.keychain.status)}</Chip>
        </div>
        <div className="card-body stack">
          <p className="small muted" style={{ margin: 0 }}>
            Linux uses <code>systemd-creds --user</code> so scheduled backups can decrypt bootstrap
            and local credentials unattended even when you are logged out.
          </p>
          <div className="row">
            <span className="small">{data.keychain.detail}</span>
            <span className="spacer" />
            {data.default_provider !== "keychain" && (
              <Button size="small" onClick={() => setDefault("keychain")}>
                Make default
              </Button>
            )}
            <Button
              size="small"
              busy={testingProvider === "keychain"}
              onClick={() => runHealth("keychain")}
            >
              Test store
            </Button>
          </div>
          {data.stored_credentials.length > 0 && (
            <div className="row">
              <span className="small muted">Sealed credentials:</span>
              {data.stored_credentials.map((cred) => (
                <span key={cred} className="row" style={{ gap: 4 }}>
                  <Chip tone="info">keychain://{cred}</Chip>
                  <Button
                    size="small"
                    kind="ghost"
                    onClick={() => setRemoving({ name: cred, credential: true })}
                  >
                    Remove
                  </Button>
                </span>
              ))}
            </div>
          )}
          {healthByProvider.keychain && (
            <DebugLog
              logs={healthByProvider.keychain.logs}
              markdown={healthByProvider.keychain.markdown}
              defaultOpen={healthByProvider.keychain.status !== "connected"}
            />
          )}
        </div>
      </section>

      {adding && (
        <section className="card" aria-label="Add password manager">
          <div className="card-head">
            <h2>Connect 1Password</h2>
          </div>
          <div className="card-body">
            <OnePasswordSetup
              view={data}
              onSaved={() => setAdding(false)}
              submitLabel="Save connection"
            />
          </div>
        </section>
      )}

      <section className="card" aria-label="Configured password managers">
        <div className="card-head">
          <Icon name="cloud" />
          <h2>Password managers</h2>
          <span className="spacer" />
          <span className="small muted">{data.providers.length} configured</span>
        </div>
        {data.providers.length === 0 ? (
          <div className="card-body">
            <p className="small muted" style={{ margin: 0 }}>
              No password managers connected yet. Click <strong>Add 1Password</strong> to connect a
              read-only service account vault alongside this computer&apos;s credential store.
            </p>
          </div>
        ) : (
          <ul className="list">
            {data.providers.map((provider) => {
              const health = healthByProvider[provider.name];
              const isEditing = editing === provider.name;
              return (
                <li key={provider.name} style={{ display: "block" }}>
                  <div className="row">
                    <div className="item-main">
                      <div className="item-title">
                        {provider.name}{" "}
                        <Chip tone={provider.writable ? "warn" : "info"}>
                          {provider.writable ? "Writable" : "Read-only"}
                        </Chip>{" "}
                        {data.default_provider === provider.name && (
                          <Chip tone="accent">Default</Chip>
                        )}
                      </div>
                      <div className="item-sub">
                        <span className="mono">{provider.scheme}://</span>
                        {provider.vault && ` · default vault: ${provider.vault}`}
                        {provider.has_token
                          ? ` · token sealed (${provider.token_ref})`
                          : " · no token configured"}
                      </div>
                    </div>
                    <div className="row">
                      <Button
                        size="small"
                        busy={testingProvider === provider.name}
                        onClick={() => runHealth(provider.name)}
                      >
                        Test connection
                      </Button>
                      {data.default_provider !== provider.name && (
                        <Button size="small" onClick={() => setDefault(provider.name)}>
                          Make default
                        </Button>
                      )}
                      <Button
                        size="small"
                        onClick={() => setEditing(isEditing ? null : provider.name)}
                      >
                        {isEditing ? "Close" : "Replace / edit"}
                      </Button>
                      <Button
                        size="small"
                        kind="danger"
                        onClick={() => setRemoving({ name: provider.name, credential: false })}
                      >
                        Remove
                      </Button>
                    </div>
                  </div>
                  {health && (
                    <div className="stack" style={{ marginTop: 12, gap: 8 }}>
                      <Notice
                        tone={health.status === "connected" ? undefined : "bad"}
                        title={health.summary}
                      >
                        {health.status === "connected" && health.vaults.length > 0 && (
                          <div className="row" style={{ marginTop: 6 }}>
                            <span className="small">Accessible vaults:</span>
                            {health.vaults.map((v) => (
                              <Chip key={v.id || v.name} tone="info">
                                {v.name}
                              </Chip>
                            ))}
                          </div>
                        )}
                      </Notice>
                      <DebugLog
                        logs={health.logs}
                        markdown={health.markdown}
                        defaultOpen={health.status !== "connected"}
                      />
                    </div>
                  )}
                  {isEditing && (
                    <div style={{ marginTop: 14 }}>
                      <OnePasswordSetup
                        view={data}
                        existing={provider}
                        onSaved={() => setEditing(null)}
                        submitLabel="Update provider"
                      />
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <section className="card" aria-label="Test a secret reference">
        <div className="card-head">
          <Icon name="check" />
          <h2>Test a secret reference</h2>
        </div>
        <div className="card-body">
          <SecretReferenceTester />
        </div>
      </section>

      <ThirdPartySecretProvidersSection />

      <Confirm
        open={removing !== null}
        title={
          removing?.credential
            ? `Remove credential ${removing.name}?`
            : `Remove secret provider ${removing?.name ?? ""}?`
        }
        confirm="Remove"
        danger
        busy={act.isPending}
        onCancel={() => setRemoving(null)}
        onConfirm={() => {
          if (!removing) return;
          act.mutate(
            {
              request: "secret_remove",
              name: removing.name,
              credential: removing.credential,
            },
            { onSuccess: () => setRemoving(null) },
          );
        }}
      >
        {removing?.credential
          ? "The sealed credential file will be deleted from this computer. Any destination referencing it will stop working until updated."
          : "The provider configuration and its sealed bootstrap token will be removed from this computer."}
      </Confirm>
    </div>
  );
}

function ThirdPartySecretProvidersSection() {
  const plugins = usePlugins();
  const act = useAct();
  const [active, setActive] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [vault, setVault] = useState("");
  const thirdParty = (plugins.data?.plugins ?? []).filter(
    (p) => !p.shipped && p.kind === "secret-provider" && p.enabled,
  );

  return (
    <section className="card" aria-label="Password-manager plugins">
      <div className="card-head">
        <Icon name="code" />
        <h2>Password-manager plugins</h2>
        <span className="spacer" />
        <Link to="/plugins" className="btn" data-size="small">
          Install a plugin…
        </Link>
      </div>
      <div className="card-body stack" style={{ gap: 10 }}>
        {thirdParty.length === 0 ? (
          <p className="small muted" style={{ margin: 0 }}>
            Need Bitwarden, KeePass, or another secret manager? Install a sandboxed{" "}
            <code>secret-provider</code> WASM plugin on the{" "}
            <Link to="/plugins">Plugins</Link> page.
          </p>
        ) : (
          thirdParty.map((p) => (
            <div key={p.id} className="stack" style={{ gap: 8 }}>
              <div className="row">
                <strong>{p.name}</strong>
                <Chip>{p.scheme ? `${p.scheme}://` : p.id}</Chip>
                <span className="spacer" />
                <Button
                  size="small"
                  onClick={() => setActive(active === p.id ? null : p.id)}
                >
                  {active === p.id ? "Close" : "Configure"}
                </Button>
              </div>
              {active === p.id && (
                <form
                  className="form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    act.mutate(
                      {
                        request: "secret_setup",
                        name: p.id,
                        kind: p.id,
                        token: token.trim() || null,
                        token_ref: null,
                        vault: vault.trim() || null,
                        writable: false,
                        make_default: false,
                      },
                      {
                        onSuccess: () => {
                          setToken("");
                          setActive(null);
                        },
                      },
                    );
                  }}
                >
                  <Field label="Bootstrap token (optional, sealed into keychain://)">
                    {(id) => (
                      <input
                        id={id}
                        type="password"
                        value={token}
                        onChange={(e) => setToken(e.target.value)}
                      />
                    )}
                  </Field>
                  <Field label="Default vault (optional)">
                    {(id) => (
                      <input
                        id={id}
                        value={vault}
                        onChange={(e) => setVault(e.target.value)}
                      />
                    )}
                  </Field>
                  {act.isError && <ErrorNotice error={act.error} />}
                  <div className="row">
                    <Button kind="primary" size="small" type="submit" busy={act.isPending}>
                      Save {p.name}
                    </Button>
                  </div>
                </form>
              )}
            </div>
          ))
        )}
      </div>
    </section>
  );
}
