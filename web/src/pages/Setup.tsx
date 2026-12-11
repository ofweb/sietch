// First-run setup: start backing up this computer, or join the computers
// that already do.

import { useRef, useState } from "react";

import { Button, Chip, ErrorNotice, Field, Icon, Notice, PageHead, Skeleton } from "../components/ui";
import { useAct, useDestinations, useSecrets, useStatus } from "../queries";
import { navigate } from "../router";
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
      )}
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

function Done({ plan }: { plan: string }) {
  const act = useAct();
  return (
    <div className="form">
      <Notice title={`Plan ${plan} is ready`}>
        It runs on its schedule from now on. The first backup takes longest.
      </Notice>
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
  const [invite, setInvite] = useState("");
  const joined = act.data?.response === "joined" ? act.data : undefined;
  if (joined) {
    return (
      <div className="form">
        <Notice title={`This computer is ${joined.device} now`}>
          {joined.inviter} invited it. Its destinations are added, each with a repository of
          this computer's own once created. Add a plan for what to back up here.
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
  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        act.mutate({ request: "join", invite, paths: {}, passwords: {} });
      }}
    >
      <Field
        label="Invite"
        hint="Paste the invite another computer made for this one. Where a destination's folder is somewhere else on this computer, join with `sietch join --path` instead."
      >
        {(id) => (
          <textarea
            id={id}
            value={invite}
            onChange={(e) => setInvite(e.target.value)}
            placeholder={'version = 1\ndevice = "desk"\n…'}
          />
        )}
      </Field>
      {act.isError && <ErrorNotice error={act.error} />}
      <div className="row">
        <Button kind="primary" type="submit" disabled={!invite.trim()} busy={act.isPending}>
          Join
        </Button>
        <Button onClick={onBack}>Back</Button>
      </div>
    </form>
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
