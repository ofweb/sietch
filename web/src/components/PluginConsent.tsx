// Reusable capability list & inline shipped-plugin confirmation (B-0004 S1 & S2).

import type { Capabilities, PluginView } from "../api.generated";
import { Button, Chip, ErrorNotice, Icon, Notice } from "./ui";
import { useAct } from "../queries";

export function CapabilityList({ capabilities }: { capabilities: Capabilities }) {
  const http = capabilities.http ?? [];
  const command = capabilities.command ?? [];
  const secrets = capabilities.secrets ?? [];
  const files = capabilities.files ?? [];
  const signIn = capabilities.sign_in;
  const empty =
    http.length === 0 &&
    command.length === 0 &&
    secrets.length === 0 &&
    files.length === 0 &&
    !signIn;

  if (empty) {
    return <p className="small muted" style={{ margin: 0 }}>No external capabilities requested.</p>;
  }

  return (
    <ul className="stack" style={{ gap: 6, margin: 0, paddingLeft: 18 }}>
      {http.map((c, idx) => (
        <li key={`http-${idx}`} className="small">
          <Chip tone="info">http</Chip> <code className="mono">{c.target}</code> — {c.reason}
        </li>
      ))}
      {command.map((c, idx) => (
        <li key={`cmd-${idx}`} className="small">
          <Chip tone="warn">command</Chip> <code className="mono">{c.target}</code> — {c.reason}
        </li>
      ))}
      {secrets.map((c, idx) => (
        <li key={`sec-${idx}`} className="small">
          <Chip tone="info">secrets</Chip> <code className="mono">{c.target}</code> — {c.reason}
        </li>
      ))}
      {files.map((c, idx) => (
        <li key={`file-${idx}`} className="small">
          <Chip tone="warn">files</Chip> <code className="mono">{c.target}</code> — {c.reason}
        </li>
      ))}
      {signIn && (
        <li className="small">
          <Chip tone="info">sign-in</Chip> {signIn}
        </li>
      )}
    </ul>
  );
}

/**
 * Concise inline capability summary shown when selecting a shipped plugin
 * during setup/onboarding before explicit grants are recorded in `sietch.toml`.
 */
export function ShippedPluginConfirm({
  plugin,
  onConfirmed,
}: {
  plugin: PluginView;
  onConfirmed?: () => void;
}) {
  const act = useAct();

  if (plugin.explicitly_configured && plugin.enabled && !plugin.needs_consent) {
    return null;
  }

  return (
    <div
      className="card"
      style={{ background: "var(--surface-2)" }}
      data-testid={`plugin-confirm-${plugin.id}`}
    >
      <div className="card-body stack" style={{ gap: 10 }}>
        <div className="row">
          <Icon name="info" />
          <strong>
            {plugin.name} plugin capabilities
          </strong>
          <Chip tone={plugin.enabled ? "info" : "warn"}>
            {plugin.enabled ? "Shipped" : "Disabled"}
          </Chip>
        </div>
        <p className="small muted" style={{ margin: 0 }}>
          {plugin.name} runs inside sietch&apos;s WASM sandbox with only the permissions listed
          below. Confirm once to record these explicit grants in your configuration.
        </p>
        <CapabilityList capabilities={plugin.requested} />
        {act.isError && <ErrorNotice error={act.error} />}
        <div className="row">
          <Button
            kind="primary"
            size="small"
            busy={act.isPending}
            onClick={() =>
              act.mutate(
                {
                  request: "plugin_enable",
                  plugin: plugin.id,
                  approve_grants: true,
                  expected_grants: plugin.requested,
                },
                { onSuccess: () => onConfirmed?.() },
              )
            }
          >
            <Icon name="check" />
            Enable &amp; continue
          </Button>
        </div>
      </div>
    </div>
  );
}

/** Renders an amber notice when a plugin is disabled or blocked on consent. */
export function PluginBlockedNotice({ plugin }: { plugin: PluginView }) {
  if (plugin.enabled) return null;
  return (
    <Notice
      tone="warn"
      title={
        plugin.needs_consent
          ? `${plugin.name} is waiting for capability approval`
          : `${plugin.name} plugin is disabled`
      }
    >
      Enable it above or on the Plugins page before using it.
    </Notice>
  );
}
