import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ask } from "../api";
import { Button, Dialog, ErrorNotice, Field, Notice } from "../components/ui";
import { useDestinations, useStatus } from "../queries";

export function RemovableDrive({
  folder,
  close,
}: {
  folder: string;
  close: () => void;
}) {
  const [mount, setMount] = useState(folder);
  const [mode, setMode] = useState("source");
  const [target, setTarget] = useState("");
  const [split, setSplit] = useState("");
  const status = useStatus(null);
  const destinations = useDestinations();
  const client = useQueryClient();
  const destination = mode === "destination";
  const request = {
    request: "enroll_drive" as const,
    mount,
    target,
    destination,
    split: mode === "split" ? split.trim() : null,
  };
  const preview = useMutation({
    mutationFn: () => ask(request, "drive_preview"),
  });
  const save = useMutation({
    mutationFn: (revision: string) =>
      ask({ ...request, revision }, "config_saved"),
    onSuccess: () => client.invalidateQueries(),
  });
  const undo = useMutation({
    mutationFn: (change: number) =>
      ask(
        { request: "config_revert", change, latest_only: true },
        "config_saved",
      ),
    onSuccess: () => client.invalidateQueries(),
  });
  const plan = status.data?.plans.find((p) => p.plan === target);
  const error =
    status.error ??
    destinations.error ??
    preview.error ??
    save.error ??
    undo.error;
  const busy = preview.isPending || save.isPending || undo.isPending;
  return (
    <Dialog
      open
      title="Removable drive"
      onClose={close}
      actions={
        <>
          <Button disabled={busy} onClick={close}>
            {save.data ? "Done" : "Cancel"}
          </Button>
          {save.data ? (
            !undo.data && (
              <Button
                busy={undo.isPending}
                onClick={() => undo.mutate(save.data.id)}
              >
                Undo
              </Button>
            )
          ) : preview.data ? (
            <>
              <Button
                disabled={busy}
                onClick={() => {
                  preview.reset();
                  save.reset();
                }}
              >
                Edit
              </Button>
              <Button
                kind="primary"
                busy={save.isPending}
                onClick={() => save.mutate(preview.data.revision)}
              >
                Confirm drive
              </Button>
            </>
          ) : (
            <Button
              kind="primary"
              disabled={
                !mount || !target || (mode === "split" && !split.trim())
              }
              busy={preview.isPending}
              onClick={() => preview.mutate()}
            >
              Review drive
            </Button>
          )}
        </>
      }
    >
      <div className="form local-detail">
        {error && <ErrorNotice error={error} />}
        {undo.data ? (
          <Notice title="Previous configuration restored" />
        ) : save.data ? (
          <Notice title="Drive enrolled">
            Work waits while this drive is disconnected.
          </Notice>
        ) : preview.data ? (
          <>
            <strong>{preview.data.mount}</strong>
            <span className="mono">UUID {preview.data.uuid}</span>
            {destination ? (
              <p>Backups and checks for {target} will wait for this drive.</p>
            ) : (
              <p>
                {preview.data.affected} saved files under this mount ·{" "}
                {plan?.destination} · {plan?.schedule}
              </p>
            )}
            {mode === "split" && (
              <Notice
                tone="warn"
                title={`Split ${target} into ${target} and ${split}`}
              >
                Only paths on this drive routed to {target} will move to {split}
                . The new plan inherits its schedule and retention. Older
                versions stay in {target} under its retention policy. Its next
                run may be held for review.
              </Notice>
            )}
            {mode === "source" && (
              <p>
                All of {target} will wait while disconnected, including any
                internal folders.
              </p>
            )}
          </>
        ) : (
          <>
            <Field label="Use this drive as">
              {(id) => (
                <select
                  id={id}
                  value={mode}
                  onChange={(event) => {
                    setMode(event.target.value);
                    setTarget("");
                  }}
                >
                  <option value="source">Source · dedicated plan</option>
                  <option value="split">Source · split by drive</option>
                  <option value="destination">Backup destination</option>
                </select>
              )}
            </Field>
            <Field
              label="Mount point"
              hint="Connect the drive and enter its mounted folder, for example /media/me/Camera."
            >
              {(id) => (
                <input
                  id={id}
                  value={mount}
                  onChange={(event) => setMount(event.target.value)}
                />
              )}
            </Field>
            <Field label={destination ? "Destination" : "Existing plan"}>
              {(id) => (
                <select
                  id={id}
                  value={target}
                  onChange={(event) => setTarget(event.target.value)}
                >
                  <option value="">Choose one</option>
                  {destination
                    ? destinations.data?.destinations
                        .filter((d) => d.plugin === "local")
                        .map((d) => <option key={d.name}>{d.name}</option>)
                    : status.data?.plans.map((p) => (
                        <option key={p.plan} value={p.plan}>
                          {p.plan} → {p.destination} · {p.schedule}
                        </option>
                      ))}
                </select>
              )}
            </Field>
            {mode === "split" && (
              <Field label="New plan name">
                {(id) => (
                  <input
                    id={id}
                    value={split}
                    onChange={(event) => setSplit(event.target.value)}
                  />
                )}
              </Field>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}
