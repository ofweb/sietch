# Running sietch on NixOS

The repository ships a Nix flake ([flake.nix](../flake.nix)) with:

- `packages.<system>.default` / `packages.<system>.sietch`: full `sietch`
  binary with embedded web UI and shipped WASM plugins.
- `packages.<system>.sietch-headless`: `sietch` built without the web UI
  (`SIETCH_SKIP_WEB=1`), with shipped WASM plugins included.
- `nixosModules.default` / `nixosModules.sietch`: a `services.sietch` systemd
  system service and socket.
- `overlays.default`: adds `sietch` and `sietch-headless` to `pkgs`.
- `devShells.<system>.default`: Rust toolchain (from `rust-toolchain.toml`),
  Node 22, pnpm, `just`, and `restic`.

## Add to a NixOS flake

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    sietch.url = "github:ofweb/sietch";
  };

  outputs = { nixpkgs, sietch, ... }: {
    nixosConfigurations.nuc = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        sietch.nixosModules.default
        ./configuration.nix
      ];
    };
  };
}
```

## Configure `services.sietch`

In `configuration.nix`:

```nix
{ pkgs, ... }:
{
  services.sietch = {
    enable = true;

    # Optional: skip the embedded web UI on a CLI-only server.
    # package = inputs.sietch.packages.${pkgs.stdenv.hostPlatform.system}.sietch-headless;

    # Optional: grant read access to directories you want to back up.
    supplementaryGroups = [ "media" ];

    # Optional: declarative config written to <configDir>/conf.d/nixos.toml.
    # <configDir>/sietch.toml and device.key stay writable so `sietch join`,
    # CLI commands, and the web UI continue to work.
    settings = {
      notify.desktop = false;
    };

    # Optional: secrets via sops-nix / agenix (`env://...`) or systemd credentials
    # (`systemd-creds://...`).
    # environmentFile = "/run/secrets/sietch.env";
    # loadCredentialsEncrypted = [ "b2-key:/etc/credstore.encrypted/sietch-b2-key" ];

    # Optional: tools on the daemon's PATH (e.g. 1Password CLI for `op://`).
    # extraPackages = [ pkgs._1password-cli ];
  };

  # Let your admin user talk to the system daemon over /run/sietch/sietch.sock.
  users.users.alice.extraGroups = [ "sietch" ];
}
```

By default, `services.sietch.installCli` and `services.sietch.wrapCli` are
enabled, so running `sietch status`, `sietch join`, or `sietch ui` over SSH as
a member of the `sietch` group talks directly to the system service.

The daemon treats symlinked configuration files as read-only. Edit
`services.sietch.settings` in Nix and rebuild to change `conf.d/nixos.toml`.
If that path already holds a local file, move it aside before enabling
declarative settings. The service refuses to overwrite it.

## Reach the web UI over SSH

The web UI listens on `127.0.0.1:7457` (configurable with
`services.sietch.uiListen`) and accepts only loopback `Host`/`Origin` headers.
Forward the port from your laptop and request a one-time sign-in link:

```bash
ssh -L 7457:127.0.0.1:7457 nuc
```

Then on the server:

```bash
sietch ui
```

Open the printed `http://127.0.0.1:7457/login?code=...` link in your local
browser.

## Check the module

On a Linux host with KVM, run `nix build .#checks.x86_64-linux.nixos-module`
(use `aarch64-linux` on ARM). The VM installs the headless service, runs the
CLI as a group member, restarts the daemon, wakes it through the socket, and
switches to a configuration with a new plan.

## Updating hashes

- Rust crates use `importCargoLock` on `Cargo.lock` and `plugins/Cargo.lock`,
  so Rust dependency updates need no manual Nix hashes.
- If `web/pnpm-lock.yaml` changes, update `pnpmDeps.hash` in
  [nix/packages.nix](../nix/packages.nix).
