// System health and redacted diagnostics for this computer (`sietch doctor`).

import { useState } from "react";

import type { CredsStatus, DoctorView, ToolCheck, UnitState } from "../api.generated";
import {
  Button,
  Chip,
  ErrorNotice,
  Icon,
  Notice,
  PageHead,
  Skeleton,
  type Tone,
} from "../components/ui";
import { count } from "../format";
import { useDoctor } from "../queries";
import { Link } from "../router";

function formatUptime(secs: number): string {
  const days = Math.floor(secs / 86_400);
  const hours = Math.floor((secs % 86_400) / 3_600);
  const mins = Math.floor((secs % 3_600) / 60);
  const rem = secs % 60;
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${mins}m`;
  if (mins > 0) return `${mins}m ${rem}s`;
  return `${rem}s`;
}

function unitStateText(unit: UnitState): string {
  return unit.state === "other" ? unit.detail : unit.state;
}

function credsTone(status: CredsStatus): Tone {
  switch (status) {
    case "tpm2_and_host":
    case "host_key_only":
      return "ok";
    case "unavailable":
      return "warn";
  }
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

function systemdSummary(view: DoctorView): { tone: Tone; label: string } {
  if (!view.systemd.available) return { tone: "info", label: "Unavailable" };
  if (view.systemd.service_state.state === "failed") return { tone: "bad", label: "Failed" };
  if (view.systemd.exec_start_matches === false || view.systemd.desktop_matches === false) {
    return { tone: "warn", label: "Path mismatch" };
  }
  if (view.systemd.service_state.state === "active") return { tone: "ok", label: "Active" };
  return { tone: "info", label: unitStateText(view.systemd.service_state) };
}

function ToolRow({ tool }: { tool: ToolCheck }) {
  const tone: Tone = tool.found ? "ok" : tool.required ? "bad" : "info";
  return (
    <li>
      <div className="item-main">
        <div className="item-title mono">{tool.name}</div>
        <div className="item-sub">
          {tool.found ? (
            <>
              <span className="mono">{tool.path ?? "found"}</span>
              {tool.version && ` · ${tool.version}`}
            </>
          ) : (
            <>Not found on daemon PATH{tool.note ? ` · ${tool.note}` : ""}</>
          )}
        </div>
      </div>
      <Chip tone={tone}>{tool.found ? "Found" : tool.required ? "Missing" : "Optional"}</Chip>
    </li>
  );
}

export function Diagnostics() {
  const doctor = useDoctor();
  const [copied, setCopied] = useState(false);

  const copyMarkdown = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_500);
    } catch {
      setCopied(false);
    }
  };

  if (doctor.isPending) {
    return (
      <>
        <PageHead title="Diagnostics">
          Checking system health and redacted environment state on this computer.
        </PageHead>
        <Skeleton lines={5} />
      </>
    );
  }

  if (doctor.isError) {
    return (
      <>
        <PageHead title="Diagnostics">
          System health and redacted environment state on this computer.
        </PageHead>
        <ErrorNotice error={doctor.error} retry={() => void doctor.refetch()} />
      </>
    );
  }

  const data = doctor.data;
  const systemd = systemdSummary(data);
  const foundTools = data.tools.filter((t) => t.found).length;
  const unconfigured = data.config.status === "unconfigured";
  const reachable = data.daemon.status === "reachable";

  return (
    <div className="stack">
      <PageHead
        title="Diagnostics"
        actions={
          <div className="row">
            <Button onClick={() => void doctor.refetch()} busy={doctor.isFetching}>
              <Icon name="retry" />
              Refresh
            </Button>
            <Button kind="primary" onClick={() => void copyMarkdown(data.markdown)}>
              <Icon name={copied ? "check" : "copy"} />
              {copied ? "Copied diagnostics" : "Copy diagnostics"}
            </Button>
          </div>
        }
      >
        Redacted system health report as seen by the daemon. Home paths are shortened to{" "}
        <code>~</code> and secret values are never included.
      </PageHead>

      {unconfigured && (
        <Notice
          title="This computer is not set up yet"
          action={
            <Link to="/setup" className="btn" data-kind="primary" data-size="small">
              Set up backups
            </Link>
          }
        >
          No destinations or plans are configured yet.
        </Notice>
      )}

      <section className="card" aria-label="Daemon and binary">
        <div className="card-head">
          <Icon name="laptop" />
          <h2>Daemon and binary</h2>
          <span className="spacer" />
          <Chip tone={reachable ? "ok" : "bad"}>{reachable ? "Reachable" : "Unreachable"}</Chip>
        </div>
        <ul className="list">
          <li>
            <div className="item-main">
              <div className="item-title">Binary</div>
              <div className="item-sub mono">{data.binary_path}</div>
            </div>
            <Chip tone="info">v{data.version}</Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Daemon</div>
              <div className="item-sub">
                <span className="mono">{data.daemon.socket}</span>
                {data.daemon.status === "reachable"
                  ? ` · uptime ${formatUptime(data.daemon.uptime_secs)} · pid ${data.daemon.pid}`
                  : ` · ${data.daemon.problem}`}
              </div>
            </div>
            <Chip tone={reachable ? "ok" : "bad"}>{reachable ? "Running" : "Stopped"}</Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Config</div>
              <div className="item-sub">
                <span className="mono">{data.config.path}</span>
                {data.config.status === "unconfigured"
                  ? " · not created yet"
                  : data.config.status === "valid"
                    ? ` · ${count(data.config.destinations, "destination")}, ${count(data.config.plans, "plan")}`
                    : ` · ${data.config.problem.message}`}
              </div>
            </div>
            <Chip
              tone={
                data.config.status === "unconfigured"
                  ? "info"
                  : data.config.status === "valid"
                    ? "ok"
                    : "bad"
              }
            >
              {data.config.status === "unconfigured"
                ? "Unconfigured"
                : data.config.status === "valid"
                  ? "Valid"
                  : "Invalid"}
            </Chip>
          </li>
        </ul>
      </section>

      <section className="card" aria-label="Linux service and desktop">
        <div className="card-head">
          <Icon name="activity" />
          <h2>Linux service and desktop</h2>
          <span className="spacer" />
          <Chip tone={systemd.tone}>{systemd.label}</Chip>
        </div>
        <ul className="list">
          <li>
            <div className="item-main">
              <div className="item-title">systemd user units</div>
              <div className="item-sub">
                {data.systemd.available
                  ? `sietch.service: ${unitStateText(data.systemd.service_state)} · sietch.socket: ${unitStateText(data.systemd.socket_state)}`
                  : (data.systemd.error ?? "systemd user session is unavailable")}
              </div>
            </div>
            <Chip tone={systemd.tone}>{unitStateText(data.systemd.service_state)}</Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Unit ExecStart alignment</div>
              <div className="item-sub">
                {data.systemd.unit_exec_start ? (
                  <span className="mono">{data.systemd.unit_exec_start}</span>
                ) : (
                  "sietch.service is not installed in ~/.config/systemd/user/"
                )}
              </div>
            </div>
            <Chip
              tone={
                data.systemd.exec_start_matches === true
                  ? "ok"
                  : data.systemd.exec_start_matches === false
                    ? "warn"
                    : "info"
              }
            >
              {data.systemd.exec_start_matches === true
                ? "Aligned"
                : data.systemd.exec_start_matches === false
                  ? "Mismatch"
                  : "Not installed"}
            </Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Application menu entry</div>
              <div className="item-sub">
                {data.systemd.desktop_installed ? (
                  <>
                    <span className="mono">{data.systemd.desktop_exec ?? "sietch.desktop"}</span>
                    {` · icon ${data.systemd.icon_installed ? "installed" : "missing"}`}
                  </>
                ) : (
                  "sietch.desktop is not installed yet"
                )}
              </div>
            </div>
            <Chip
              tone={
                data.systemd.desktop_installed && data.systemd.desktop_matches !== false
                  ? "ok"
                  : data.systemd.desktop_matches === false
                    ? "warn"
                    : "info"
              }
            >
              {!data.systemd.desktop_installed
                ? "Not installed"
                : data.systemd.desktop_matches === false
                  ? "Mismatch"
                  : "Aligned"}
            </Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Linger</div>
              <div className="item-sub">{data.systemd.linger_note}</div>
            </div>
            <Chip tone={data.systemd.linger === true ? "ok" : "info"}>
              {data.systemd.linger === true
                ? "yes"
                : data.systemd.linger === false
                  ? "no"
                  : "unknown"}
            </Chip>
          </li>
        </ul>
      </section>

      <section className="card" aria-label="Credential store and external tools">
        <div className="card-head">
          <Icon name="info" />
          <h2>Credential store and tools</h2>
          <span className="spacer" />
          <Chip tone={credsTone(data.credentials.status)}>
            {credsLabel(data.credentials.status)}
          </Chip>
        </div>
        <ul className="list">
          <li>
            <div className="item-main">
              <div className="item-title">{data.credentials.backend}</div>
              <div className="item-sub">{data.credentials.detail}</div>
              {data.credentials.stderr && (
                <pre className="diagnostic-pre">{data.credentials.stderr}</pre>
              )}
            </div>
            <Chip tone={credsTone(data.credentials.status)}>
              {credsLabel(data.credentials.status)}
            </Chip>
          </li>
          <li>
            <div className="item-main">
              <div className="item-title">Tools on daemon PATH</div>
              <div className="item-sub">
                {foundTools} of {data.tools.length} checked tools available
              </div>
            </div>
          </li>
          {data.tools.map((tool) => (
            <ToolRow key={tool.name} tool={tool} />
          ))}
        </ul>
      </section>
    </div>
  );
}
