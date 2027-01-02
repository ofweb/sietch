// First-run setup: start backing up this computer, or join the computers
// that already do.

import { useRef, useState } from "react";

import type { JoinInspectView, RecoveryItem, RecoveryTier } from "../api.generated";
import { ShippedPluginConfirm } from "../components/PluginConsent";
import { Button, Chip, ErrorNotice, Field, Icon, Notice, PageHead, Skeleton } from "../components/ui";
import {
  useAct,
  useDestinations,
  usePlugins,
  useRecoverySummary,
  useSecrets,
  useStatus,
} from "../queries";
import { Link, navigate } from "../router";
import { AddDestination } from "./Destinations";
import { OnePasswordSetup } from "./Secrets";

const schedules = [
  { value: "hourly", label: "Every hour" },
  { value: "every 6h", label: "Every 6 hours" },
  { value: "daily", label: "Once a day" },
  { value: "daily 03:00", label: "Every night at 03:00" },
  { value: "weekly", label: "Once a week" },
  { value: "manual", label: "Only when I start it" },
];

type Step = "start" | "secrets" | "destination" | "plan" | "done" | "join";

function Steps({ step }: { step: Step }) {
  const order: [Step, string][] = [
    ["secrets", "1. Secrets"],
    ["destination", "2. Destination"],
    ["plan", "3. Plan"],
    ["done", "4. Back up"],
  ];
  const at = order.findIndex(([s]) => s === step);
  return (
    <ol className="steps" aria-label="Steps">
      {order.map(([s, label], i) => (
        <li
          key={s}
          aria-current={s === step ? "step" : undefined}
          data-done={i < at ? "true" : undefined}
        >
          {label}
        </li>
      ))}
    </ol>
  );
}

function Start({ onFresh, onJoin }: { onFresh: () => void; onJoin: () => void }) {
  return (
    <div className="choices">
      <button type="button" className="choice" onClick={onFresh} style={{ textAlign: "left" }}>
        <Icon name="folder" />
        <span>
          <strong>Start backing up this computer</strong>
          <br />
          <span className="small muted">
            Choose where backups go and which folders to back up.
          </span>
        </span>
      </button>
      <button type="button" className="choice" onClick={onJoin} style={{ textAlign: "left" }}>
        <Icon name="devices" />
        <span>
          <strong>Join my other computers</strong>
          <br />
          <span className="small muted">
            With an invite from one of them (Devices → Invite a computer).
          </span>
        </span>
      </button>
    </div>
  );
}

function PickSecrets({ onDone }: { onDone: () => void }) {
  const secrets = useSecrets();
  const plugins = usePlugins();
  const [show1Password, setShow1Password] = useState(false);

  if (secrets.isPending) return <Skeleton lines={4} />;
  if (secrets.isError) {
    return (
      <div className="stack">
        <ErrorNotice error={secrets.error} retry={() => void secrets.refetch()} />
        <div className="row">
          <Button onClick={onDone}>Skip to destination</Button>
        </div>
      </div>
    );
  }
  const data = secrets.data;
  const existing1p = data.providers.find((p) => p.kind === "1password");
  const onePasswordPlugin = plugins.data?.plugins.find((p) => p.id === "1password");
  const thirdPartySecretPlugins = (plugins.data?.plugins ?? []).filter(
    (p) => !p.shipped && p.kind === "secret-provider" && p.enabled,
  );

  return (
    <div className="stack">
      <p className="small muted" style={{ margin: 0 }}>
        Choose where backup passwords and cloud credentials live. You can add or change providers
        any time on the Secrets page.
      </p>

      <div className="choices">
        <button
          type="button"
          className="choice"
          onClick={onDone}
          style={{ textAlign: "left" }}
        >
          <Icon name="key" />
          <span style={{ flex: 1 }}>
            <strong>This computer&apos;s credential store</strong>{" "}
            <Chip tone={data.keychain.status === "unavailable" ? "warn" : "ok"}>
              {data.keychain.status === "tpm2_and_host"
                ? "TPM2 + host"
                : data.keychain.status === "host_key_only"
                  ? "Host-key only"
                  : "Unavailable"}
            </Chip>
            <br />
            <span className="small muted">
              Uses Linux <code>systemd-creds --user</code> so unattended backups still work when
              logged out. Continues in one click.
            </span>
          </span>
        </button>

        <button
          type="button"
          className="choice"
          onClick={() => setShow1Password((v) => !v)}
          style={{ textAlign: "left" }}
        >
          <Icon name="cloud" />
          <span style={{ flex: 1 }}>
            <strong>1Password</strong>{" "}
            {existing1p ? (
              <Chip tone="ok">Connected ({existing1p.name})</Chip>
            ) : data.one_password_cli.found ? (
              <Chip tone="info">op found</Chip>
            ) : (
              <Chip tone="warn">op not found</Chip>
            )}
            <br />
            <span className="small muted">
              Keep backup passwords and cloud tokens in a dedicated read-only <code>sietch</code>{" "}
              vault.
            </span>
          </span>
        </button>
      </div>

      {show1Password && (
        <div className="stack">
          {onePasswordPlugin && <ShippedPluginConfirm plugin={onePasswordPlugin} />}
          <div className="card">
            <div className="card-body">
              <OnePasswordSetup
                view={data}
                existing={existing1p}
                onSaved={() => onDone()}
                submitLabel={existing1p ? "Update & continue" : "Save & continue"}
              />
            </div>
          </div>
        </div>
      )}

      {thirdPartySecretPlugins.length > 0 && (
        <div className="small muted">
          Installed secret-provider plugins:{" "}
          {thirdPartySecretPlugins.map((p) => p.name).join(", ")}.{" "}
          <Link to="/secrets">Configure on Secrets</Link>
        </div>
      )}

      <div className="small muted">
        Use another password manager? <Link to="/plugins">Install a secret-provider plugin…</Link>
      </div>
    </div>
  );
}

function PickDestination({ onPicked }: { onPicked: (name: string) => void }) {
  const destinations = useDestinations();
  const usable = destinations.data?.destinations.filter((d) => d.state === "ready") ?? [];
  const [adding, setAdding] = useState(false);
  // Decided once: the destination this step adds shows up in the list
  // before the request that added it answers, and swapping the form out
  // then would lose that answer.
  const choose = useRef<boolean | null>(null);
  if (choose.current === null && destinations.data) choose.current = usable.length > 0;
  if (choose.current && !adding) {
    return (
      <div className="form">
        <p style={{ margin: 0 }}>Back up to a destination this computer already has:</p>
        <div className="row">
          {usable.map((d) => (
            <Button key={d.name} onClick={() => onPicked(d.name)}>
              {d.name}
            </Button>
          ))}
          <Button kind="ghost" onClick={() => setAdding(true)}>
            <Icon name="plus" />
            Another one
          </Button>
        </div>
      </div>
    );
  }
  return <AddDestination submit="Continue" onDone={onPicked} />;
}

function Plan({ destination, onDone }: { destination: string; onDone: (plan: string) => void }) {
  const act = useAct();
  const [name, setName] = useState("documents");
  const [folders, setFolders] = useState("~/Documents\n~/Pictures");
  const [schedule, setSchedule] = useState("daily");
  const list = folders
    .split("\n")
    .map((f) => f.trim())
    .filter(Boolean);
  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        act.mutate(
          { request: "plan_add", plan: name.trim(), destination, schedule, folders: list },
          { onSuccess: () => onDone(name.trim()) },
        );
      }}
    >
      <Field label="Plan name" hint={`It backs up to ${destination}.`}>
        {(id) => <input id={id} value={name} onChange={(e) => setName(e.target.value)} />}
      </Field>
      <Field
        label="Folders to back up"
        hint="One per line; ~ is your home folder. Rules can fine-tune this later."
      >
        {(id) => (
          <textarea
            id={id}
            value={folders}
            onChange={(e) => setFolders(e.target.value)}
            style={{ minHeight: 90, fontFamily: "var(--mono)" }}
          />
        )}
      </Field>
      <Field label="How often">
        {(id) => (
          <select id={id} value={schedule} onChange={(e) => setSchedule(e.target.value)}>
            {schedules.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </select>
        )}
      </Field>
      {act.isError && <ErrorNotice error={act.error} />}
      <div className="row">
        <Button
          kind="primary"
          type="submit"
          disabled={!name.trim() || list.length === 0}
          busy={act.isPending}
        >
          Add plan
        </Button>
      </div>
    </form>
  );
}

function RecoveryRow({ item }: { item: RecoveryItem }) {
  const act = useAct();
  const [copied, setCopied] = useState(false);

  const copyDerived = () => {
    if (!item.destination) return;
    act.mutate(
      { request: "dest_password", destination: item.destination, device: null },
      {
        onSuccess: async (res) => {
          if (res.response === "password") {
            try {
              await navigator.clipboard.writeText(res.password);
              setCopied(true);
              window.setTimeout(() => setCopied(false), 2_500);
            } catch {
              setCopied(false);
            }
          }
        },
      },
    );
  };

  return (
    <li>
      <div className="item-main">
        <div className="item-title">
          {item.label}{" "}
          <Chip
            tone={
              item.tier === "off_machine"
                ? "ok"
                : item.tier === "local_only"
                  ? "warn"
                  : "info"
            }
          >
            {item.provider}
          </Chip>
        </div>
        <div className="item-sub">
          <span className="mono">
            {item.source.kind === "device_key"
              ? "derived from device.key"
              : item.source.reference}
          </span>{" "}
          — {item.note}
        </div>
      </div>
      {item.source.kind === "device_key" && item.destination && (
        <Button size="small" busy={act.isPending} onClick={copyDerived}>
          <Icon name={copied ? "check" : "copy"} />
          {copied ? "Copied password" : "Copy password"}
        </Button>
      )}
    </li>
  );
}

function RecoveryGroup({
  title,
  items,
  tone,
}: {
  title: string;
  items: RecoveryItem[];
  tone: "ok" | "warn" | "info";
}) {
  if (items.length === 0) return null;
  return (
    <section className="card" aria-label={title}>
      <div className="card-head">
        <h3>{title}</h3>
        <span className="spacer" />
        <Chip tone={tone}>{items.length}</Chip>
      </div>
      <ul className="list">
        {items.map((item, idx) => (
          <RecoveryRow key={`${item.label}-${idx}`} item={item} />
        ))}
      </ul>
    </section>
  );
}

function Done({ plan }: { plan: string }) {
  const act = useAct();
  const recovery = useRecoverySummary();
  const byTier = (tier: RecoveryTier) =>
    (recovery.data?.items ?? []).filter((item) => item.tier === tier);

  return (
    <div className="form">
      <Notice title={`Plan ${plan} is ready`}>
        It runs on its schedule from now on. Review where your recovery-critical secrets live below,
        then start the first backup.
      </Notice>

      {recovery.data && recovery.data.items.length > 0 && (
        <div className="stack" aria-label="Recovery summary">
          <RecoveryGroup
            title="Safe off this computer"
            items={byTier("off_machine")}
            tone="ok"
          />
          <RecoveryGroup
            title="Only on this computer (back these up)"
            items={byTier("local_only")}
            tone="warn"
          />
          <RecoveryGroup
            title="Replaceable machine-local logins"
            items={byTier("replaceable")}
            tone="info"
          />
        </div>
      )}

      {act.isError && <ErrorNotice error={act.error} />}
      <div className="row">
        <Button
          kind="primary"
          busy={act.isPending}
          onClick={() =>
            act.mutate(
              { request: "enqueue", job: { kind: "run", plan }, wait: false },
              { onSuccess: () => navigate("/") },
            )
          }
        >
          <Icon name="play" />
          Back up now
        </Button>
        <Button onClick={() => navigate("/")}>Later</Button>
      </div>
    </div>
  );
}

function Join({ onBack }: { onBack: () => void }) {
  const act = useAct();
  const inspectAct = useAct();
  const secrets = useSecrets();
  const [invite, setInvite] = useState("");
  const [inspection, setInspection] = useState<JoinInspectView | null>(null);
  const [connect1p, setConnect1p] = useState(false);
  const [passwordOverrides, setPasswordOverrides] = useState<Record<string, string>>({});

  const lastInvite = useRef("");
  const inspect = (text: string, joinWhenReady = false) => {
    lastInvite.current = text;
    if (!text.trim()) {
      setInspection(null);
      return;
    }
    inspectAct.mutate(
      { request: "join_inspect", invite: text },
      {
        onSuccess: (res) => {
          if (lastInvite.current !== text || res.response !== "join_inspect") return;
          setInspection(res);
          setConnect1p(res.missing_providers.includes("op"));
          const ready = res.checks.every(c => c.resolvable || (c.field === "password" && !!passwordOverrides[c.destination]?.trim()));
          if (joinWhenReady && ready) {
            act.mutate({ request: "join", invite: text, paths: {}, passwords: passwordsPayload });
          }
        },
        onError: () => setInspection(null),
      },
    );
  };

  const joined = act.data?.response === "joined" ? act.data : undefined;
  if (joined) {
    return (
      <div className="form">
        <Notice title={`This computer is ${joined.device} now`}>
          Waiting for {joined.inviter} to process the pairing request. Its destinations are added, each with a repository of this
          computer&apos;s own once created. Add a plan for what to back up here.
        </Notice>
        <div className="row">
          <Button kind="primary" onClick={() => navigate("/destinations")}>
            Destinations
          </Button>
          <Button onClick={() => navigate("/")}>Overview</Button>
        </div>
      </div>
    );
  }

  const passwordsPayload: Record<string, string> = Object.fromEntries(
    Object.entries(passwordOverrides)
      .map(([k, v]) => [k, v.trim()] as const)
      .filter(([, v]) => v.length > 0),
  );

  return (
    <div className="form">
      <Field
        label="Invite"
        hint="Paste the invite another computer made for this one. Sietch checks any secret providers it references before joining."
      >
        {(id) => (
          <textarea
            id={id}
            value={invite}
            disabled={act.isPending || inspectAct.isPending}
            onChange={(e) => {
              lastInvite.current = e.target.value;
              setInvite(e.target.value);
              setConnect1p(false);
              setPasswordOverrides({});
              inspectAct.reset();
              setInspection(null);
            }}
            placeholder={'version = 1\ndevice = "desk"\n…'}
          />
        )}
      </Field>

      <div className="row">
        <Button
          size="small"
          disabled={!invite.trim()}
          busy={inspectAct.isPending}
          onClick={() => inspect(invite)}
        >
          {inspection ? "Check access again" : "Review invite"}
        </Button>
      </div>

      {inspectAct.error && <ErrorNotice error={inspectAct.error}/>}
      {inspection && (
        <div className="stack" aria-label="Invite secret check">
          <Notice
            tone={inspection.missing_providers.length > 0 ? "warn" : undefined}
            title={`Invite for ${inspection.device} from ${inspection.from}`}
          >
            {inspection.missing_providers.length > 0
              ? `Missing secret provider(s) on this computer: ${inspection.missing_providers.join(", ")}. Connect them below or override per-destination references.`
              : `${inspection.destinations.length} destination(s) checked.`}
          </Notice>

          <p>Check that {inspection.from} sent this invite for {inspection.device} before joining.</p>
          {inspection.missing_providers.includes("op") && secrets.data && (
            <div className="stack">
              <div className="row">
                <Button size="small" onClick={() => setConnect1p((v) => !v)}>
                  {connect1p ? "Hide 1Password setup" : "Connect 1Password inline"}
                </Button>
              </div>
              {connect1p && (
                <div className="card">
                  <div className="card-body">
                    <OnePasswordSetup
                      view={secrets.data}
                      onSaved={() => {
                        setConnect1p(false);
                        inspect(invite);
                      }}
                      submitLabel="Save 1Password & re-check invite"
                    />
                  </div>
                </div>
              )}
            </div>
          )}

          {inspection.checks.some(c => c.scheme === "op" && !c.resolvable) && !inspection.missing_providers.includes("op") && (
            <Notice tone="warn" title="1Password needs attention">
              Unlock the vault or restore access to the listed items, then check again.
            </Notice>
          )}
          {inspection.checks.some(c => !c.resolvable) && (
            <ul className="list card">
              {inspection.checks.filter(c => !c.resolvable).map((c, idx) => (
                <li key={idx}>
                  <div className="item-main">
                    <div className="item-title mono">
                      {c.destination}.{c.field} → {c.reference}
                    </div>
                    <div className="item-sub">
                      {c.error ?? "Cannot resolve on this computer"}
                    </div>
                  </div>
                  <Chip tone="warn">Needs attention</Chip>
                </li>
              ))}
            </ul>
          )}

          {inspection.destinations.some(d => d.needs_sign_in) &&
            <Notice title="Cloud sign-in needed">After joining, sign in under Destinations for {inspection.destinations.filter(d => d.needs_sign_in).map(d => d.name).join(", ")}.</Notice>}
          <details>
          <summary>Advanced repository password overrides</summary>
          {inspection.destinations.map((dest) => (
            <Field
              key={dest.name}
              label={`Override repository password for ${dest.name} (optional)`}
              hint={
                dest.needs_sign_in
                  ? "After joining, open Destinations → Edit / Sign in to sign this computer in to Google Drive."
                  : "Leave blank to derive from device.key."
              }
            >
              {(id) => (
                <input
                  id={id}
                  className="mono"
                  value={passwordOverrides[dest.name] ?? ""}
                  onChange={(e) =>
                    setPasswordOverrides((prev) => ({ ...prev, [dest.name]: e.target.value }))
                  }
                  placeholder="keychain://… or op://…"
                />
              )}
            </Field>
          ))}
          </details>
        </div>
      )}

      {act.isError && <ErrorNotice error={act.error} />}
      <div className="row">
        <Button kind="primary" onClick={() => inspect(invite, true)} disabled={!inspection} busy={act.isPending || inspectAct.isPending}>
          Join
        </Button>
        <Button onClick={onBack}>Back</Button>
      </div>
    </div>
  );
}

export function Setup() {
  const status = useStatus(null);
  const [step, setStep] = useState<Step>("start");
  const [destination, setDestination] = useState("");
  const [plan, setPlan] = useState("");
  return (
    <div className="welcome" style={{ margin: "0 auto" }}>
      <PageHead title="Set up backups">
        {status.data ? `This computer is called ${status.data.device}.` : undefined}
      </PageHead>
      <section className="card">
        <div className="card-body">
          {step !== "start" && step !== "join" && <Steps step={step} />}
          {step === "start" && (
            <Start onFresh={() => setStep("secrets")} onJoin={() => setStep("join")} />
          )}
          {step === "join" && <Join onBack={() => setStep("start")} />}
          {step === "secrets" && <PickSecrets onDone={() => setStep("destination")} />}
          {step === "destination" && (
            <PickDestination
              onPicked={(name) => {
                setDestination(name);
                setStep("plan");
              }}
            />
          )}
          {step === "plan" && (
            <Plan
              destination={destination}
              onDone={(name) => {
                setPlan(name);
                setStep("done");
              }}
            />
          )}
          {step === "done" && <Done plan={plan} />}
        </div>
      </section>
    </div>
  );
}
