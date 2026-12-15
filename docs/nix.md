# Nix

sietch's repository is a Nix flake. It builds `sietch` with the web UI and
the shipped plugins inside, from the Rust version in `rust-toolchain.toml`,
and has modules for NixOS and home-manager that run the daemon the way
`sietch daemon install` does: a systemd user socket and service for each
user. It's Linux only for now, like sietch.

## Try it

```bash
nix run github:ofweb/sietch -- --help
```

## NixOS

Add the flake to your system flake and turn sietch on. Every user who logs
in gets the daemon; their config stays in `~/.config/sietch`, as anywhere
else.

```nix
{
  inputs.sietch.url = "github:ofweb/sietch";

  outputs = { nixpkgs, sietch, ... }: {
    nixosConfigurations.desk = nixpkgs.lib.nixosSystem {
      modules = [
        sietch.nixosModules.default
        {
          services.sietch.enable = true;
          # Keep backing up on schedule while these users are logged out
          # (`loginctl enable-linger`).
          services.sietch.backUpWhileLoggedOut = [ "alice" ];
        }
      ];
    };
  };
}
```

## home-manager

For one user, on NixOS or any other Linux:

```nix
{
  imports = [ sietch.homeManagerModules.default ];
  services.sietch.enable = true;
}
```

Backing up while logged out is `loginctl enable-linger`, as without Nix.

## Either way

Then set sietch up as the [README](../README.md#install-it-for-real) says,
from `sietch dest add` on. Don't run `sietch daemon install`: Nix already
installed the daemon, and `sietch ui` and `sietch doctor` find its units
where Nix put them.

The package is also in the flake's overlay (`sietch.overlays.default`), as
`pkgs.sietch`.

## Working on sietch

`nix develop` gives you everything `scripts/gate.sh` and the justfile use:
the pinned Rust with its wasm32 target, Node 22, pnpm, just, nextest, restic
and a Chromium for the web UI tests. `nix flake check` builds the package
and starts a NixOS VM to check that the module's daemon answers
`sietch status`.

When `web/pnpm-lock.yaml` changes, the hash of the web UI's dependencies in
`nix/package.nix` changes with it: `nix build` fails and prints the new one
to put there.
