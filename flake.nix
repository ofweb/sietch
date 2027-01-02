{
  description = "Encrypted household backups on restic's format, with CLI, daemon, and embedded web UI";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      lib = nixpkgs.lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems =
        f:
        lib.genAttrs systems (
          system:
          let
            pkgs = import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            };
          in
          f pkgs
        );
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          built = pkgs.callPackage ./nix/packages.nix { };
        in
        {
          inherit (built)
            sietch
            sietch-headless
            sietch-plugins
            sietch-wasm
            sietch-web
            ;
          default = built.sietch;
        }
      );

      overlays.default = final: _prev:
        let
          pkgsWithRust =
            if final ? rust-bin then
              final
            else
              final.extend rust-overlay.overlays.default;
          built = pkgsWithRust.callPackage ./nix/packages.nix { };
        in
        {
          inherit (built) sietch sietch-headless;
        };

      nixosModules = {
        sietch = import ./nix/module.nix self;
        default = self.nixosModules.sietch;
      };

      devShells = forAllSystems (
        pkgs:
        let
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        in
        {
          default = pkgs.mkShell {
            packages = [
              rustToolchain
              pkgs.aws-lc
              pkgs.just
              pkgs.nodejs_22
              pkgs.pkg-config
              pkgs.pnpm_10
              pkgs.restic
              pkgs.rustPlatform.bindgenHook
              pkgs.zstd
            ];
          };
        }
      );

      checks = forAllSystems (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
        in
        {
          sietch-headless = self.packages.${system}.sietch-headless;
          sietch = self.packages.${system}.sietch;
          nixos-module = pkgs.testers.runNixOSTest {
            name = "sietch-nixos-module";
            nodes.machine = {
              imports = [ self.nixosModules.default ];
              users.users.alice = {
                isNormalUser = true;
                extraGroups = [ "sietch" ];
              };
              services.sietch = {
                enable = true;
                package = self.packages.${system}.sietch-headless;
                settings = {
                  notify.desktop = false;
                  destination.local = {
                    plugin = "local";
                    path = "/var/lib/sietch/backups";
                    check = "manual";
                  };
                };
              };
              specialisation.updated.configuration.services.sietch.settings.plan.docs = {
                destination = "local";
                schedule = "manual";
              };
            };
            testScript = ''
              import json

              def plans():
                  status = json.loads(machine.succeed("su - alice -c 'sietch status --json'"))
                  assert not status.get("config_problem"), status
                  return [plan["plan"] for plan in status["plans"]]

              machine.wait_for_unit("sietch.socket")
              machine.wait_for_unit("sietch.service")
              assert plans() == []
              machine.succeed("systemctl restart sietch.service")
              assert plans() == []
              machine.succeed("systemctl stop sietch.service")
              machine.succeed("test -S /run/sietch/sietch.sock")
              assert plans() == []
              machine.wait_for_unit("sietch.service")
              machine.succeed("/run/current-system/specialisation/updated/bin/switch-to-configuration test")
              machine.wait_for_unit("sietch.service")
              assert plans() == ["docs"]
            '';
          };
        }
      );
    };
}
