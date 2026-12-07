// Where backups go: each destination, whether it can be reached, and
// adding, creating and removing them.

import { useState } from "react";

import type { DestinationView } from "../api.generated";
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
import { useAct, useDestinations, useStatus } from "../queries";

const states: Record<string, { tone: Tone; text: string }> = {
  ready: { tone: "ok", text: "Ready" },
  empty: { tone: "warn", text: "No repository yet" },
  unreachable: { tone: "bad", text: "Can't be reached" },
};

function pluginName(plugin: string): string {
  return plugin === "local" ? "Folder" : plugin === "gdrive" ? "Google Drive" : plugin;
}

type Kind = "local" | "gdrive";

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
  const [name, setName] = useState("");
  const [kind, setKind] = useState<Kind>("local");
  const [path, setPath] = useState("");
  const [folder, setFolder] = useState("sietch");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [token, setToken] = useState("");
  const [password, setPassword] = useState("");
  const [added, setAdded] = useState<string | null>(null);

  const settings: Record<string, string> =
    kind === "local"
      ? { path }
      : {
          folder,
          client_id: clientId,
          client_secret: clientSecret,
          ...(token.trim() ? { token: token.trim() } : {}),
        };
  const ready =
    name.trim() &&
    (kind === "local" ? path.trim() : clientId.trim() && clientSecret.trim());

  const create = (destination: string) =>
    init.mutate(
      { request: "dest_init", destination, new_chunker_params: false },
      { onSuccess: () => onDone(destination) },
    );

  const submitForm = () => {
    const destination = name.trim();
    add.mutate(
      {
        request: "dest_add",
        destination,
        plugin: kind,
        settings,
        password: password.trim() || null,
      },
      {
        onSuccess: () => {
          setAdded(destination);
          create(destination);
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
            {kind === "gdrive" && (
              <Notice title="Sign this computer in to Google Drive">
                Run <code>sietch dest sign-in {added}</code> in a terminal, keep the token it
                prints in your password manager, and set the destination's token to its
                reference. Then create the repository.
              </Notice>
            )}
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
              <span className="small muted">A folder in your My Drive.</span>
            </span>
          </label>
        </div>
      </fieldset>
      <Field label="Name" hint="How plans refer to it: usb, nas, drive.">
        {(id) => (
          <input
            id={id}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={kind === "local" ? "usb" : "drive"}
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
      ) : (
        <>
          <Notice title="You need your own Google OAuth client">
            docs/google-drive.md says how to make one: it can only see the files sietch
            creates.
          </Notice>
          <Field label="Folder in My Drive">
            {(id) => <input id={id} value={folder} onChange={(e) => setFolder(e.target.value)} />}
          </Field>
          <Field label="Client ID">
            {(id) => (
              <input
                id={id}
                value={clientId}
                onChange={(e) => setClientId(e.target.value)}
                placeholder="1234-abc.apps.googleusercontent.com"
              />
            )}
          </Field>
          <Field label="Client secret" hint="A secret reference, never the secret itself.">
            {(id) => (
              <input
                id={id}
                value={clientSecret}
                onChange={(e) => setClientSecret(e.target.value)}
                placeholder="op://Family/sietch-drive/client-secret"
              />
            )}
          </Field>
          <Field
            label="Token (optional)"
            hint={
              <>
                Where the token from <code>sietch dest sign-in</code> is kept. Leave it empty
                and sign in afterwards.
              </>
            }
          >
            {(id) => (
              <input
                id={id}
                value={token}
                onChange={(e) => setToken(e.target.value)}
                placeholder="op://Family/sietch-drive/token"
              />
            )}
          </Field>
        </>
      )}
      <Field
        label="Password (optional)"
        hint="A secret reference. Leave it empty and this computer makes its own from its key."
      >
        {(id) => (
          <input
            id={id}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="op://Family/usb/password"
          />
        )}
      </Field>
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
  const [asking, setAsking] = useState(false);
  const state = states[dest.state] ?? { tone: "bad" as Tone, text: dest.state };
  return (
    <section className="card" aria-label={dest.name} data-testid={`dest-${dest.name}`}>
      <div className="card-head">
        <Icon name={dest.plugin === "gdrive" ? "cloud" : "drive"} />
        <h2>{dest.name}</h2>
        <Chip>{pluginName(dest.plugin)}</Chip>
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
        {dest.problem && (
          <Notice tone={dest.state === "unreachable" ? "bad" : "warn"} title={dest.problem} />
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
          It goes from this computer's config. Its backups stay where they are, readable with
          sietch or restic. A destination a plan still uses can't be removed.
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
        Where this computer's backups go. Each holds a repository of this computer's own.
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
