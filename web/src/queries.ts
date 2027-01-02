// What the pages read, and how changes from the event socket refresh it.

import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { ApiError, ask } from "./api";
import type { Change, ConfigText, DeviceId, JobView, PlanId, Request } from "./api.generated";

export const keys = {
  status: (device: DeviceId | null) => ["status", device] as const,
  queue: ["queue"] as const,
  devices: ["devices"] as const,
  destinations: ["destinations"] as const,
  inbox: ["inbox"] as const,
  receives: ["receives"] as const,
  runs: (device: DeviceId) => ["runs", device] as const,
  listing: (device: DeviceId, path: string, run: number | null) =>
    ["listing", device, path, run] as const,
  history: (device: DeviceId, path: string) => ["history", device, path] as const,
  compare: (device: DeviceId, path: string, from: number, to: number) =>
    ["compare", device, path, from, to] as const,
  config: ["config"] as const,
  configHistory: ["config_history"] as const,
  doctor: ["doctor"] as const,
  secrets: ["secrets"] as const,
  plugins: ["plugins"] as const,
  pluginGuide: (plugin: string) => ["plugin_guide", plugin] as const,
  recovery: ["recovery"] as const,
  destGuide: (plugin: string) => ["dest_guide", plugin] as const,
  preview: (files: ConfigText[], plan: PlanId | null) => ["preview", files, plan] as const,
};

// Other devices go quiet and plans fall due without anything happening
// here, so what depends on the time is read again now and then.
const EVERY_MINUTE = 60_000;

export const useStatus = (device: DeviceId | null) =>
  useQuery({
    queryKey: keys.status(device),
    queryFn: () => ask({ request: "status", device }, "status"),
    refetchInterval: EVERY_MINUTE,
  });

export const useQueue = () =>
  useQuery({ queryKey: keys.queue, queryFn: () => ask({ request: "queue" }, "queue") });

export const useDevices = () =>
  useQuery({
    queryKey: keys.devices,
    queryFn: () => ask({ request: "devices" }, "devices"),
    refetchInterval: EVERY_MINUTE,
  });

export const useDestinations = () =>
  useQuery({
    queryKey: keys.destinations,
    queryFn: () => ask({ request: "dest_list" }, "destinations"),
  });

export const useInbox = () =>
  useQuery({
    queryKey: keys.inbox,
    queryFn: () => ask({ request: "inbox" }, "inbox"),
    refetchInterval: EVERY_MINUTE,
  });

/** Copies of other devices' files kept on this one. */
export const useReceives = () =>
  useQuery({
    queryKey: keys.receives,
    queryFn: () => ask({ request: "receive_list" }, "receives"),
    refetchInterval: EVERY_MINUTE,
  });

export const useRuns = (device: DeviceId | null) =>
  useQuery({
    queryKey: keys.runs(device ?? ""),
    queryFn: () => ask({ request: "runs", device }, "runs"),
    enabled: device !== null,
  });

export const useListing = (device: DeviceId | null, path: string, run: number | null) =>
  useQuery({
    queryKey: keys.listing(device ?? "", path, run),
    queryFn: () => ask({ request: "ls", device, path, run }, "listing"),
    enabled: device !== null,
  });

export const useHistory = (device: DeviceId, path: string | null) =>
  useQuery({
    queryKey: keys.history(device, path ?? ""),
    queryFn: () => ask({ request: "history", device, path: path ?? "/" }, "history"),
    enabled: path !== null,
  });

export const useComparison = (
  device: DeviceId,
  path: string,
  runs: { from: number; to: number } | null,
) =>
  useQuery({
    queryKey: keys.compare(device, path, runs?.from ?? 0, runs?.to ?? 0),
    queryFn: () =>
      ask(
        { request: "compare", device, path, from: runs?.from ?? 0, to: runs?.to ?? 0 },
        "compared",
      ),
    enabled: runs !== null,
  });

/** This device's config files, and what `~` is here. */
export const useConfig = () =>
  useQuery({
    queryKey: keys.config,
    queryFn: () => ask({ request: "config_show" }, "config"),
  });

export const useConfigHistory = () =>
  useQuery({
    queryKey: keys.configHistory,
    queryFn: () => ask({ request: "config_history" }, "config_history"),
  });

export const useDoctor = () =>
  useQuery({
    queryKey: keys.doctor,
    queryFn: () => ask({ request: "doctor" }, "doctor"),
  });

export const useSecrets = () =>
  useQuery({
    queryKey: keys.secrets,
    queryFn: () => ask({ request: "secrets_list" }, "secrets"),
  });

export const usePlugins = () =>
  useQuery({
    queryKey: keys.plugins,
    queryFn: () => ask({ request: "plugin_list" }, "plugins"),
  });

export const usePluginGuide = (plugin: string, enabled = true) =>
  useQuery({
    queryKey: keys.pluginGuide(plugin),
    queryFn: () => ask({ request: "plugin_guide", plugin }, "plugin_guide"),
    enabled,
    staleTime: Infinity,
  });

export const useRecoverySummary = () =>
  useQuery({
    queryKey: keys.recovery,
    queryFn: () => ask({ request: "recovery_summary" }, "recovery_summary"),
  });

export const useDestGuide = (plugin: string, enabled = true) =>
  useQuery({
    queryKey: keys.destGuide(plugin),
    queryFn: () => ask({ request: "dest_guide", plugin }, "dest_guide"),
    enabled,
    staleTime: Infinity,
  });

/** What the rules pick on this computer, with `files` (edits not saved
 * yet) standing in for the files they name. */
export const usePreview = (files: ConfigText[] | null, plan: PlanId | null) =>
  useQuery({
    queryKey: keys.preview(files ?? [], plan),
    queryFn: () => ask({ request: "preview", files: files ?? [], plan }, "preview"),
    enabled: files !== null,
    // Walking the disk takes a moment: keep showing the last tree meanwhile.
    placeholderData: (previous) => previous,
  });

/** Why a path is backed up or not, asked for on demand and asked again
 * when the staged files or the saved config change. */
export function useExplanation(files: ConfigText[]) {
  const [asked, setAsked] = useState<string | null>(null);
  const query = useQuery({
    queryKey: ["explain", asked, files] as const,
    queryFn: () => ask({ request: "explain", path: asked ?? "", files }, "explained"),
    enabled: asked !== null,
    placeholderData: (previous) => previous,
  });
  return {
    ...query,
    ask: (next: string) => (next === asked ? void query.refetch() : setAsked(next)),
  };
}

/** A request that changes something; the event socket brings the result. */
export function useAct() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: Request) => ask(request, answerFor(request)),
    // The socket says what changed, but a slow socket shouldn't leave the
    // page behind what the user just did.
    onSettled: () => client.invalidateQueries(),
  });
}

/** The answer each changing request gets. */
function answerFor(request: Request) {
  switch (request.request) {
    case "enqueue":
    case "retry":
      return "queued" as const;
    case "move":
    case "prioritize":
    case "cancel":
    case "pause":
    case "resume":
      return "queue" as const;
    case "dest_init":
      return "initialised" as const;
    case "dest_add":
    case "dest_set":
    case "dest_remove":
    case "plan_add":
    case "receive_add":
    case "receive_remove":
    case "secret_default":
      return "config_changed" as const;
    case "dest_guide":
      return "dest_guide" as const;
    case "dest_password":
      return "password" as const;
    case "dest_sign_in":
      return "sign_in_status" as const;
    case "pending_secret":
      return "pending_secret" as const;
    case "recovery_summary":
      return "recovery_summary" as const;
    case "join_inspect":
      return "join_inspect" as const;
    case "secret_setup":
      return "secret_setup_result" as const;
    case "secret_store":
      return "secret_stored" as const;
    case "secret_health":
      return "secret_health" as const;
    case "secret_test":
      return "secret_test" as const;
    case "secret_remove":
      return "secret_removed" as const;
    case "plugin_install":
    case "plugin_enable":
    case "plugin_disable":
    case "plugin_update":
      return "plugin_updated" as const;
    case "plugin_remove":
      return "plugin_removed" as const;
    case "plugin_guide":
      return "plugin_guide" as const;
    case "plugin_test":
      return "plugin_test" as const;
    case "config_set":
    case "config_revert":
      return "config_saved" as const;
    case "invite":
      return "invited" as const;
    case "join":
      return "joined" as const;
    case "device_remove":
      return "devices" as const;
    case "run_release":
      return "released" as const;
    default:
      return "ok" as const;
  }
}

// A finished run, or records from another device, add to the catalog.
const catalog = [["local_files"], ["runs"], ["listing"], ["history"], ["compare"]];

const refreshes: Record<Exclude<Change["change"], "progress" | "lagged">, string[][]> = {
  status: [["status"], ["inbox"], ["receives"], ...catalog],
  queue: [["queue"], ["status"], ["receives"]],
  devices: [["devices"], ["status"], ["inbox"], ...catalog],
  destinations: [["destinations"]],
  config: [
    ["local_files"],
    ["status"],
    ["destinations"],
    ["inbox"],
    ["receives"],
    ["config"],
    ["config_history"],
    ["doctor"],
    ["secrets"],
    ["recovery"],
    ["preview"],
    ["explain"],
  ],
};

function withProgress(job: JobView, change: Extract<Change, { change: "progress" }>): JobView {
  return job.id === change.job ? { ...job, progress: change.progress } : job;
}

function apply(client: QueryClient, change: Change) {
  if (change.change === "lagged") {
    void client.invalidateQueries();
    return;
  }
  if (change.change === "progress") {
    client.setQueryData(keys.queue, (queue: Awaited<ReturnType<typeof ask<"queue">>> | undefined) =>
      queue && { ...queue, running: queue.running.map((job) => withProgress(job, change)) },
    );
    return;
  }
  for (const key of refreshes[change.change]) {
    void client.invalidateQueries({ queryKey: key });
  }
}

export type Live = "connecting" | "live" | "offline";

/** Follows the daemon's changes for as long as the page is open. */
export function useLiveUpdates(enabled: boolean): Live {
  const client = useQueryClient();
  const [live, setLive] = useState<Live>("connecting");
  useEffect(() => {
    if (!enabled) return;
    let socket: WebSocket | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let delay = 500;
    let stopped = false;
    const open = () => {
      const url = new URL("/api/events", window.location.href);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      socket = new WebSocket(url);
      socket.onopen = () => {
        delay = 500;
        setLive("live");
        // Whatever happened while disconnected.
        void client.invalidateQueries();
      };
      socket.onmessage = (message) => {
        try {
          apply(client, JSON.parse(String(message.data)) as Change);
        } catch {
          // A change this page doesn't know: fetch everything.
          void client.invalidateQueries();
        }
      };
      socket.onclose = () => {
        if (stopped) return;
        setLive("offline");
        retry = setTimeout(open, delay);
        delay = Math.min(delay * 2, 10_000);
      };
    };
    open();
    return () => {
      stopped = true;
      clearTimeout(retry);
      socket?.close();
    };
  }, [client, enabled]);
  return live;
}

export function isSignedOut(error: unknown): boolean {
  return error instanceof ApiError && error.signedOut;
}
