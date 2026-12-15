# `sietch`, with the web UI, the rule engine and the shipped plugins built
# into the one binary, like `just release` builds it.
{
  lib,
  makeRustPlatform,
  rustToolchain,
  fetchPnpmDeps,
  pnpmConfigHook,
  pnpm_10,
  nodejs_22,
  nodejs-slim_22,
  aws-lc,
  pkg-config,
  sqlite,
  zstd,
  symlinkJoin,
}:

let
  rustPlatform = makeRustPlatform {
    cargo = rustToolchain;
    rustc = rustToolchain;
  };
  pnpm = pnpm_10.override { nodejs-slim = nodejs-slim_22; };
  workspace = (lib.importTOML ../Cargo.toml).workspace.package;

  root = ../.;
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../rust-toolchain.toml
      ../crates
      ../plugins
      ../dist
      # Plugin and help text include these.
      ../docs
      (lib.fileset.difference ../web (
        lib.fileset.unions (
          map lib.fileset.maybeMissing [
            ../web/node_modules
            ../web/dist
            ../web/test-results
            ../web/playwright-report
            ../web/screenshots
            ../web/src/engine/sietch.wasm
          ]
        )
      ))
    ];
  };

  # The shipped plugins are a workspace of their own with their own lock
  # file, built by `sietch-plugin-host`'s build script; both sets of crates
  # go in the one vendor directory cargo is pointed at.
  cargoDeps = symlinkJoin {
    # The name importCargoLock gives its output, which its cargo config
    # inside refers to.
    name = "cargo-vendor-dir";
    paths = [
      (rustPlatform.importCargoLock { lockFile = ../Cargo.lock; })
      (rustPlatform.importCargoLock { lockFile = ../plugins/Cargo.lock; })
    ];
  };
in
rustPlatform.buildRustPackage (finalAttrs: {
  pname = "sietch";
  inherit (workspace) version;
  inherit src cargoDeps;

  pnpmDeps = fetchPnpmDeps {
    inherit (finalAttrs) pname version src;
    inherit pnpm;
    sourceRoot = "${finalAttrs.src.name}/web";
    fetcherVersion = 5;
    hash = "sha256-UNfAH4iAAKquNIUqbvxg/2e65FyI4bXoQIRHgMv4LH8=";
  };
  pnpmRoot = "web";

  nativeBuildInputs = [
    nodejs_22
    pnpm
    pnpmConfigHook
    pkg-config
    # libsqlite3-sys's bindings to the session extension.
    rustPlatform.bindgenHook
  ];

  # nixpkgs has these C libraries' crates link its own builds instead of
  # building them again: rustic's TLS and compression, and SQLite, whose
  # build here has the session extension records need.
  buildInputs = [
    aws-lc
    sqlite
    zstd
  ];

  cargoBuildFlags = [
    "--package"
    "sietch-cli"
  ];

  # `sietch-web`'s build script would run pnpm itself when web/dist is
  # missing; building it first keeps that inside this phase, where pnpm's
  # store is the one fetched above. `pnpm build` builds the rule engine with
  # the vendored crates too.
  preBuild = ''
    (cd web && pnpm build)
  '';

  # The tests need restic, a systemd user session and a browser: they run in
  # `scripts/gate.sh`, from the dev shell.
  doCheck = false;

  # The same files `sietch daemon install` writes, pointing at this build,
  # where NixOS's `systemd.packages` and home-manager look for them.
  postInstall = ''
    for unit in sietch.socket sietch.service; do
      install -Dm644 dist/systemd/$unit $out/lib/systemd/user/$unit
    done
    install -Dm644 dist/desktop/sietch.desktop $out/share/applications/sietch.desktop
    install -Dm644 dist/desktop/sietch.svg $out/share/icons/hicolor/scalable/apps/sietch.svg
    substituteInPlace $out/lib/systemd/user/sietch.service $out/share/applications/sietch.desktop \
      --replace-fail /usr/bin/sietch $out/bin/sietch
  '';

  meta = {
    description = "Backups for a household's computers, on restic's format";
    homepage = workspace.repository;
    license = lib.licenses.agpl3Plus;
    mainProgram = "sietch";
    platforms = lib.platforms.linux;
  };
})
