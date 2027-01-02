{
  description = "sietch: backups for a household's computers, on restic's format";

  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixos-unstable/nixexprs.tar.xz";
    # The toolchain pinned in rust-toolchain.toml, wasm32 target included.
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
      inherit (nixpkgs) lib;
      # Linux first (ADR 0007); macOS joins with M13.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f (pkgsFor system));
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
    in
    {
      packages = forAllSystems (pkgs: rec {
        sietch = pkgs.callPackage ./nix/package.nix { rustToolchain = toolchainFor pkgs; };
        default = sietch;
      });

      overlays.default = final: _prev: {
        sietch = self.packages.${final.stdenv.hostPlatform.system}.sietch;
      };

      nixosModules.default = import ./nix/nixos-module.nix self;
      homeManagerModules.default = import ./nix/home-manager-module.nix self;

      # Everything `scripts/gate.sh` and the justfile use.
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = [
            (toolchainFor pkgs)
            pkgs.rust-analyzer
            pkgs.cargo-nextest
            pkgs.just
            pkgs.nodejs_22
            (pkgs.pnpm_10.override { nodejs-slim = pkgs.nodejs-slim_22; })
            pkgs.restic
            pkgs.cmake
            pkgs.rustPlatform.bindgenHook
            pkgs.perl
            pkgs.playwright-driver.browsers
          ];
          # The web UI tests use Nix's Chromium; Playwright's own download
          # doesn't run on NixOS.
          PLAYWRIGHT_BROWSERS_PATH = pkgs.playwright-driver.browsers;
          PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
        };
      });

      checks = forAllSystems (pkgs: {
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.sietch;
        nixos-module = pkgs.testers.runNixOSTest (import ./nix/nixos-test.nix self);
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
