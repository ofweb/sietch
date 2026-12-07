// Simulated computers for the UI tests, as the Rust end-to-end tests make
// them: each with its own home, config, data, clock and daemon, sharing a
// destination folder.

import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

export const BIN = process.env.SIETCH_BIN ?? resolve(import.meta.dirname, "../../target/debug/sietch");

/** 2026-01-05 00:00 UTC: the same start as the Rust tests. */
export const T = 1_767_571_200;
export const DAY = 86_400;

export class Computer {
  readonly root: string;
  private daemonProcess?: ChildProcess;

  constructor(root: string, config: string | null) {
    this.root = root;
    mkdirSync(join(root, "config"), { recursive: true });
    mkdirSync(join(root, "home/Documents"), { recursive: true });
    if (config !== null) writeFileSync(join(root, "config/sietch.toml"), config);
    this.setClock(T);
  }

  get home() {
    return join(this.root, "home");
  }

  setClock(at: number) {
    writeFileSync(join(this.root, "clock"), String(at));
  }

  env(): NodeJS.ProcessEnv {
    return {
      ...process.env,
      HOME: this.home,
      SIETCH_CONFIG_DIR: join(this.root, "config"),
      SIETCH_HOME: join(this.root, "data"),
      XDG_RUNTIME_DIR: join(this.root, "run"),
      SIETCH_TEST_CLOCK: join(this.root, "clock"),
      SIETCH_UI_LISTEN: "127.0.0.1:0",
      // Slow enough that a big backup can be watched and cancelled.
      SIETCH_TEST_READ_LIMIT: String(4 * 1024 * 1024),
    };
  }

  sietch(...args: string[]): string {
    return execFileSync(BIN, args, { env: this.env(), cwd: this.root, encoding: "utf8" });
  }

  /** Syncs records; an unreachable destination is fine. */
  sync() {
    try {
      this.sietch("sync");
    } catch {
      // The USB disk isn't plugged in.
    }
  }

  write(file: string, contents: string | Buffer) {
    const path = join(this.home, file);
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, contents);
  }

  async start() {
    const socket = join(this.root, "run/sietch/sietch.sock");
    this.daemonProcess = spawn(BIN, ["daemon"], {
      env: this.env(),
      stdio: ["ignore", "ignore", "inherit"],
    });
    const started = Date.now();
    while (!(await answers(socket))) {
      if (this.daemonProcess.exitCode !== null) throw new Error("the daemon exited at once");
      if (Date.now() - started > 20_000) throw new Error(`no daemon on ${socket}`);
      await new Promise((r) => setTimeout(r, 25));
    }
  }

  stop() {
    this.daemonProcess?.kill("SIGKILL");
    this.daemonProcess = undefined;
  }

  /** A one-time link that signs a browser in. */
  link(): string {
    return this.sietch("ui", "--no-browser").trim();
  }
}

function answers(socket: string): Promise<boolean> {
  if (!existsSync(socket)) return Promise.resolve(false);
  return new Promise((done) => {
    const conn = connect(socket);
    conn.on("connect", () => {
      conn.destroy();
      done(true);
    });
    conn.on("error", () => done(false));
  });
}

const laptopConfig = (nas: string, usb: string) => `[device]
id = "laptop"

[destination.nas]
plugin = "local"
path   = "${nas}"

# A USB disk that isn't plugged in.
[destination.usb]
plugin = "local"
path   = "${usb}"

[plan.documents]
destination = "nas"
schedule    = "manual"

[plan.videos]
destination = "nas"
schedule    = "manual"

[plan.usb-weekly]
destination = "usb"
schedule    = "weekly"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["documents", "usb-weekly"]

[[rule]]
name   = "videos"
match  = "glob:~/Videos/**"
action = "include"
to     = ["videos"]

[[test]]
path   = "~/Documents/letter.txt"
expect = "include"
to     = ["documents", "usb-weekly"]
`;

const deskPlans = `
[plan.documents]
destination = "nas"
schedule    = "daily"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["documents"]
`;

/** Bytes that don't compress, so a backup of them takes a while. */
function noise(size: number): Buffer {
  const out = Buffer.alloc(size);
  let x = 0x9e3779b9;
  for (let i = 0; i < size; i += 1) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    out[i] = x & 0xff;
  }
  return out;
}

export interface World {
  dir: string;
  laptop: Computer;
  desk: Computer;
  /** A computer with no config at all: first-run setup. */
  fresh: Computer;
  nas: string;
  stop(): void;
}

/**
 * A laptop and a desk paired through a shared folder. The desk backed up
 * once and was switched off; three days on, the laptop sees it as silent
 * and its plan overdue. The laptop's weekly plan to an unplugged USB disk
 * fails.
 */
export async function makeWorld(): Promise<World> {
  const dir = mkdtempSync(join(tmpdir(), "sietch-ui-"));
  const nas = join(dir, "nas");
  mkdirSync(nas);
  const laptop = new Computer(join(dir, "laptop"), laptopConfig(nas, join(dir, "unplugged/usb")));
  await laptop.start();
  laptop.sietch("dest", "init", "nas", "--new-chunker-params");
  laptop.write("Documents/letter.txt", "Dear desk,\n");
  laptop.write("Documents/taxes/2025.pdf", noise(40_000));
  laptop.write("Videos/holiday.mkv", noise(48 * 1024 * 1024));
  laptop.sietch("run", "documents", "--wait");
  laptop.sietch("invite", "desk", "--out", "invite.toml");

  const desk = new Computer(join(dir, "desk"), "");
  await desk.start();
  desk.sietch("join", join(laptop.root, "invite.toml"));
  const config = execFileSync("cat", [join(desk.root, "config/sietch.toml")], { encoding: "utf8" });
  writeFileSync(join(desk.root, "config/sietch.toml"), config + deskPlans);
  desk.sietch("dest", "init", "nas", "--new-chunker-params");
  desk.write("Documents/desk.txt", "from the desk\n");
  desk.write("Documents/budget.txt", "rent 900\n");
  desk.sietch("run", "documents", "--wait");
  // A second run two hours on: the budget changes, recipes are new.
  desk.setClock(T + 2 * 3600);
  desk.write("Documents/budget.txt", "rent 950\nfood 300\n");
  desk.write("Documents/recipes.txt", "bread\n");
  desk.sietch("run", "documents", "--wait");
  laptop.sync();
  desk.sync();
  laptop.sync();
  desk.stop();

  laptop.setClock(T + 3 * DAY);
  // The weekly plan is due, and fails: the USB disk isn't there.
  try {
    laptop.sietch("run", "usb-weekly", "--wait");
  } catch {
    // As it should.
  }

  const fresh = new Computer(join(dir, "fresh"), null);
  mkdirSync(join(dir, "fresh-usb"));
  fresh.write("Documents/notes.txt", "first file\n");
  await fresh.start();

  return {
    dir,
    laptop,
    desk,
    fresh,
    nas,
    stop() {
      laptop.stop();
      desk.stop();
      fresh.stop();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}
