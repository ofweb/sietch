// Sandboxed WASM plugin management: shipped plugins, third-party install,
// explicit capability consent, update approval, embedded guides, and live
// sandboxed tests with host-captured redacted diagnostics (B-0004).

import { useState } from "react";

import type { PluginKind, PluginTestView, PluginView } from "../api.generated";
import { DebugLog, Markdown } from "../components/DebugLog";
import { CapabilityList } from "../components/PluginConsent";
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
import { useAct, usePluginGuide, usePlugins } from "../queries";

function kindLabel(kind: PluginKind): string {
  switch (kind) {
    case "storage":
      return "Storage";
    case "secret-provider":
      return "Secret provider";
    case "notifier":
      return "Notifier";
  }
}

function statusChip(plugin: PluginView): { tone?: Tone; text: string } {
  if (plugin.needs_consent && plugin.pending_expanded.length > 0 && plugin.explicitly_configured) {
    return { tone: "warn", text: "Update needs approval" };
  }
  if (plugin.needs_consent) {
    return { tone: "warn", text: "Awaiting consent" };
  }
  if (plugin.enabled) {
    return { tone: "ok", text: "Enabled" };
  }
  return { text: "Disabled" };
}

function PluginGuidePanel({ pluginId }: { pluginId: string }) {
  const guide = usePluginGuide(pluginId, true);
  if (guide.isPending) return <Skeleton lines={3} />;
  if (guide.isError) return <ErrorNotice error={guide.error} />;
  return (
    <div className="card" style={{ background: "var(--surface-2)" }}>
      <div className="card-body">
        <Markdown text={guide.data.markdown} />
      </div>
    </div>
  );
}

function PluginCard({ plugin }: { plugin: PluginView }) {
  const act = useAct();
  const [showGuide, setShowGuide] = useState(false);
  const [showTest, setShowTest] = useState(false);
  const [askingRemove, setAskingRemove] = useState(false);
  const [testSettings, setTestSettings] = useState<Record<string, string>>(() => {
    const initial: Record<string, string> = {};
    for (const f of plugin.fields) {
      if (f.default_value) initial[f.key] = f.default_value;
    }
    return initial;
  });
  const [testResult, setTestResult] = useState<PluginTestView | null>(null);
  const [updateExpanded, setUpdateExpanded] = useState<string[] | null>(null);

  const chip = statusChip(plugin);

  const runTest = (e: React.FormEvent) => {
    e.preventDefault();
    const cleaned: Record<string, string> = {};
    for (const [k, v] of Object.entries(testSettings)) {
      if (v.trim()) cleaned[k] = v.trim();
    }
    act.mutate(
      { request: "plugin_test", plugin: plugin.id, settings: cleaned },
      {
        onSuccess: (res) => {
          if (res.response === "plugin_test") setTestResult(res);
        },
      },
    );
  };

  return (
    <section className="card" aria-label={plugin.name} data-testid={`plugin-${plugin.id}`}>
      <div className="card-head">
        <Icon
          name={
            plugin.kind === "storage"
              ? "cloud"
              : plugin.kind === "secret-provider"
                ? "key"
                : "inbox"
          }
        />
        <h2>{plugin.name}</h2>
        <span className="mono small muted">{plugin.id}</span>
        <Chip>{kindLabel(plugin.kind)}</Chip>
        <Chip tone={plugin.shipped ? "info" : undefined}>
          {plugin.shipped ? "Shipped" : "Third-party"}
        </Chip>
        <span className="spacer" />
        <Chip tone={chip.tone}>{chip.text}</Chip>
      </div>

      <div className="card-body stack" style={{ gap: 12 }}>
        <p className="small muted" style={{ margin: 0 }}>
          {plugin.summary}{" "}
          <span className="faint mono">v{plugin.version}</span>
        </p>

        {plugin.source && (
          <div className="small muted">
            Source: <code className="mono">{plugin.source}</code>
          </div>
        )}

        {plugin.prerequisites.length > 0 && (
          <div className="stack" style={{ gap: 4 }}>
            <strong className="small">CLI prerequisites</strong>
            {plugin.prerequisites.map((pre) => (
              <div key={pre.binary} className="row" style={{ gap: 8 }}>
                <Chip tone={pre.found ? "ok" : "warn"}>
                  {pre.binary}: {pre.found ? pre.version || "found" : "not found"}
                </Chip>
                <span className="small muted">{pre.reason}</span>
              </div>
            ))}
          </div>
        )}

        {plugin.needs_consent ? (
          <div
            className="card"
            style={{ background: "var(--surface-2)" }}
            data-testid={`consent-${plugin.id}`}
          >
            <div className="card-body stack" style={{ gap: 10 }}>
              <div className="row">
                <Icon name="alert" />
                <strong>Review requested capabilities before enabling</strong>
              </div>
              {plugin.pending_expanded.length > 0 && (
                <Notice
                  tone="warn"
                  title={`New capabilities requested: ${plugin.pending_expanded.join(", ")}`}
                >
                  Execution is blocked until you explicitly approve these permissions.
                </Notice>
              )}
              <CapabilityList capabilities={plugin.requested} />
              <div className="row">
                <Button
                  kind="primary"
                  size="small"
                  busy={act.isPending}
                  onClick={() => {
                    setUpdateExpanded(null);
                    act.mutate({
                      request: "plugin_enable",
                      plugin: plugin.id,
                      approve_grants: true,
                      expected_grants: plugin.requested,
                    });
                  }}
                >
                  <Icon name="check" />
                  Approve &amp; enable
                </Button>
              </div>
            </div>
          </div>
        ) : (
          <details className="guide-details">
            <summary>Granted capabilities</summary>
            <div style={{ paddingTop: 8 }}>
              <CapabilityList capabilities={plugin.granted} />
            </div>
          </details>
        )}

        {updateExpanded && updateExpanded.length > 0 && (
          <Notice
            tone="warn"
            title={`Update blocked: new capabilities (${updateExpanded.join(", ")})`}
          >
            Review the permissions above and click Approve &amp; enable to continue using this
            plugin.
          </Notice>
        )}

        {act.isError && <ErrorNotice error={act.error} />}

        <div className="row" style={{ flexWrap: "wrap" }}>
          {!plugin.needs_consent &&
            (plugin.enabled ? (
              <Button
                size="small"
                busy={act.isPending}
                onClick={() => act.mutate({ request: "plugin_disable", plugin: plugin.id })}
              >
                Disable
              </Button>
            ) : (
              <Button
                kind="primary"
                size="small"
                busy={act.isPending}
                onClick={() =>
                  act.mutate({
                    request: "plugin_enable",
                    plugin: plugin.id,
                    approve_grants: true,
                    expected_grants: plugin.requested,
                  })
                }
              >
                Enable
              </Button>
            ))}

          <Button size="small" onClick={() => setShowGuide((v) => !v)}>
            <Icon name="file" />
            {showGuide ? "Hide guide" : "Setup guide"}
          </Button>

          {plugin.enabled && (
            <Button size="small" onClick={() => setShowTest((v) => !v)}>
              <Icon name="activity" />
              {showTest ? "Close test" : "Test"}
            </Button>
          )}

          {!plugin.shipped && (
            <>
              <Button
                size="small"
                busy={act.isPending}
                onClick={() =>
                  act.mutate(
                    { request: "plugin_update", plugin: plugin.id },
                    {
                      onSuccess: (res) => {
                        if (res.response === "plugin_updated" && res.expanded.length > 0) {
                          setUpdateExpanded(res.expanded);
                        }
                      },
                    },
                  )
                }
              >
                <Icon name="retry" />
                Update
              </Button>
              <Button
                size="small"
                kind="danger"
                onClick={() => setAskingRemove(true)}
              >
                Remove
              </Button>
            </>
          )}
        </div>

        {showGuide && <PluginGuidePanel pluginId={plugin.id} />}

        {showTest && (
          <form
            className="card"
            style={{ background: "var(--surface-2)" }}
            onSubmit={runTest}
          >
            <div className="card-body stack" style={{ gap: 10 }}>
              <strong>Live sandboxed plugin test</strong>
              {plugin.fields.map((f) => (
                <Field key={f.key} label={f.label} hint={f.hint ?? undefined}>
                  {(id) => (
                    <input
                      id={id}
                      className={f.secret ? "mono" : undefined}
                      value={testSettings[f.key] ?? ""}
                      onChange={(e) =>
                        setTestSettings((prev) => ({ ...prev, [f.key]: e.target.value }))
                      }
                      placeholder={f.placeholder ?? undefined}
                    />
                  )}
                </Field>
              ))}
              <div className="row">
                <Button kind="primary" size="small" type="submit" busy={act.isPending}>
                  Run test
                </Button>
              </div>
              {testResult && (
                <div className="stack" style={{ gap: 8 }}>
                  <Notice
                    tone={testResult.ok ? undefined : "bad"}
                    title={testResult.summary}
                  >
                    {testResult.capability_denied && (
                      <div>Capability denied: {testResult.capability_denied}</div>
                    )}
                    {testResult.add_only === true && (
                      <div>Add-only (protected against ransomware)</div>
                    )}
                    {testResult.warning && <div>{testResult.warning}</div>}
                  </Notice>
                  <DebugLog
                    logs={testResult.logs}
                    markdown={testResult.markdown}
                    defaultOpen={!testResult.ok}
                  />
                </div>
              )}
            </div>
          </form>
        )}

        <Confirm
          open={askingRemove}
          title={`Remove ${plugin.name}?`}
          confirm="Remove plugin"
          danger
          busy={act.isPending}
          onConfirm={() =>
            act.mutate(
              { request: "plugin_remove", plugin: plugin.id },
              { onSuccess: () => setAskingRemove(false) },
            )
          }
          onCancel={() => setAskingRemove(false)}
        >
          <p>
            Removes the third-party plugin <code className="mono">{plugin.id}</code> and its
            capability grants from this computer.
          </p>
        </Confirm>
      </div>
    </section>
  );
}

export function Plugins() {
  const plugins = usePlugins();
  const install = useAct();
  const [source, setSource] = useState("");
  const [dev, setDev] = useState(false);

  const submitInstall = (e: React.FormEvent) => {
    e.preventDefault();
    if (!source.trim()) return;
    install.mutate(
      { request: "plugin_install", source: source.trim(), dev },
      {
        onSuccess: () => {
          setSource("");
        },
      },
    );
  };

  return (
    <>
      <PageHead title="Plugins">
        Sandboxed WASM plugins run with zero capabilities until explicitly approved.
      </PageHead>

      <div className="stack">
        <section className="card" aria-label="Install a third-party plugin">
          <div className="card-head">
            <Icon name="plus" />
            <h2>Install third-party plugin</h2>
          </div>
          <div className="card-body">
            <form className="form" onSubmit={submitInstall}>
              <Field
                label={dev ? "Local plugin folder" : "Pinned git URL"}
                hint={
                  dev
                    ? "Folder containing `plugin.toml` and its compiled `.wasm` binary."
                    : "Must be pinned to a tag or commit (`git+https://...#<tag-or-commit>`). Never executes before you approve its capabilities."
                }
              >
                {(id) => (
                  <input
                    id={id}
                    className="mono"
                    value={source}
                    onChange={(e) => setSource(e.target.value)}
                    placeholder={
                      dev
                        ? "/path/to/sietch-plugin-s3"
                        : "git+https://github.com/example/sietch-plugin-s3#v0.1.0"
                    }
                  />
                )}
              </Field>
              <label className="row small" style={{ cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={dev}
                  onChange={(e) => setDev(e.target.checked)}
                />
                <span>Load from a local development folder (`sietch plugin dev`)</span>
              </label>
              {install.isError && <ErrorNotice error={install.error} />}
              <div className="row">
                <Button
                  kind="primary"
                  size="small"
                  type="submit"
                  disabled={!source.trim()}
                  busy={install.isPending}
                >
                  <Icon name="download" />
                  Install &amp; review capabilities
                </Button>
              </div>
            </form>
          </div>
        </section>

        {plugins.isPending ? (
          <Skeleton lines={5} />
        ) : plugins.isError ? (
          <ErrorNotice error={plugins.error} retry={() => void plugins.refetch()} />
        ) : (
          <>
            {plugins.data.plugins.some((p) => !p.shipped) && (
              <div className="stack">
                <h2 className="small muted" style={{ margin: 0, textTransform: "uppercase" }}>
                  Third-party plugins
                </h2>
                {plugins.data.plugins
                  .filter((p) => !p.shipped)
                  .map((p) => (
                    <PluginCard key={p.id} plugin={p} />
                  ))}
              </div>
            )}

            <div className="stack">
              <h2 className="small muted" style={{ margin: 0, textTransform: "uppercase" }}>
                Shipped plugins
              </h2>
              {plugins.data.plugins
                .filter((p) => p.shipped)
                .map((p) => (
                  <PluginCard key={p.id} plugin={p} />
                ))}
            </div>
          </>
        )}
      </div>
    </>
  );
}
