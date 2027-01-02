{
  lib,
  stdenv,
  makeRustPlatform,
  rust-bin,
  pkg-config,
  aws-lc,
  zstd,
  nodejs_22,
  pnpm_10,
  fetchPnpmDeps,
  pnpmConfigHook,
  wasm-bindgen-cli_0_2_126,
}:
let
  fs = lib.fileset;
  root = ../.;

  cargoToml = lib.importTOML ../Cargo.toml;
  version = cargoToml.workspace.package.version;

  rustToolchain = rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
  rustPlatform = makeRustPlatform {
    cargo = rustToolchain;
    rustc = rustToolchain;
  };

  meta = {
    description = "Encrypted household backups on restic's format, with CLI, daemon, and embedded web UI";
    homepage = "https://github.com/ofweb/sietch";
    license = lib.licenses.agpl3Plus;
    mainProgram = "sietch";
    platforms = lib.platforms.linux;
  };

  pluginsSrc = fs.toSource {
    inherit root;
    fileset = fs.unions [
      ../Cargo.toml
      ../plugins
      ../crates
    ];
  };

  rustWorkspaceSrc = fs.toSource {
    inherit root;
    fileset = fs.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../dist
      ../docs/backblaze-b2.md
      ../docs/1password.md
      ../docs/google-drive.md
      ../docs/ntfy.md
    ];
  };

  webSrc = fs.toSource {
    root = ../web;
    fileset = fs.difference ../web (
      fs.unions [
        (fs.maybeMissing ../web/node_modules)
        (fs.maybeMissing ../web/public/rune)
        (fs.maybeMissing ../web/dist)
        (fs.maybeMissing ../web/screenshots)
        (fs.maybeMissing ../web/test-results)
      ]
    );
  };

  # Shipped WASM plugins (`plugins/*`) have their own Cargo.lock and target
  # wasm32-unknown-unknown. Building them in a dedicated derivation keeps
  # vendoring clean and lets `sietch` and `sietch-headless` share them.
  sietch-plugins = stdenv.mkDerivation {
    pname = "sietch-plugins";
    inherit version;
    src = pluginsSrc;

    cargoRoot = "plugins";
    cargoDeps = rustPlatform.importCargoLock {
      lockFile = ../plugins/Cargo.lock;
    };

    nativeBuildInputs = [
      rustToolchain
      rustPlatform.cargoSetupHook
    ];

    buildPhase = ''
      runHook preBuild
      (
        cd plugins
        cargo build --offline --frozen --target wasm32-unknown-unknown --release
      )
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      out_wasm="plugins/target/wasm32-unknown-unknown/release"
      cp "$out_wasm/sietch_plugin_b2.wasm" "$out/b2.wasm"
      cp "$out_wasm/sietch_plugin_1password.wasm" "$out/1password.wasm"
      cp "$out_wasm/sietch_plugin_gdrive.wasm" "$out/gdrive.wasm"
      cp "$out_wasm/sietch_plugin_ntfy.wasm" "$out/ntfy.wasm"
      runHook postInstall
    '';
  };

  # Rule-evaluation engine compiled to WASM for the browser UI.
  sietch-wasm = stdenv.mkDerivation {
    pname = "sietch-wasm";
    inherit version;
    src = rustWorkspaceSrc;

    cargoDeps = rustPlatform.importCargoLock {
      lockFile = ../Cargo.lock;
    };

    nativeBuildInputs = [
      rustToolchain
      rustPlatform.cargoSetupHook
    ];

    buildPhase = ''
      runHook preBuild
      cargo build --offline --frozen \
        --package sietch-wasm \
        --target wasm32-unknown-unknown \
        --profile wasm
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp target/wasm32-unknown-unknown/wasm/sietch_wasm.wasm "$out/sietch.wasm"
      runHook postInstall
    '';
  };

  sietch-rune = stdenv.mkDerivation {
    pname = "sietch-rune";
    inherit version;
    src = fs.toSource {
      inherit root;
      fileset = fs.unions [
        ../Cargo.toml
        ../crates
        ../ui/Cargo.toml
        ../ui/Cargo.lock
        ../ui/src
        ../ui/preview.json
      ];
    };

    cargoRoot = "ui";
    cargoDeps = rustPlatform.importCargoLock {
      lockFile = ../ui/Cargo.lock;
      outputHashes."rune-0.0.1" = "sha256-NwekxcwhH4v5YFI+KTJxh62SUmlVM3HUrRlQcLxMM6g=";
    };

    nativeBuildInputs = [
      (rust-bin.fromRustupToolchainFile ../ui/rust-toolchain.toml)
      rustPlatform.cargoSetupHook
      wasm-bindgen-cli_0_2_126
    ];

    buildPhase = ''
      runHook preBuild
      cargo build --manifest-path ui/Cargo.toml --offline --frozen --lib --release --target wasm32-unknown-unknown
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      wasm-bindgen --target web --no-typescript --out-dir "$out" ui/target/wasm32-unknown-unknown/release/sietch_ui.wasm
      runHook postInstall
    '';
  };

  # The shared Rune module includes the rule engine.
  sietch-web = stdenv.mkDerivation (finalAttrs: {
    pname = "sietch-web";
    inherit version;
    src = webSrc;

    pnpmDeps = fetchPnpmDeps {
      inherit (finalAttrs) pname version src;
      pnpm = pnpm_10;
      fetcherVersion = 5;
      hash = "sha256-LRgi5WCukvkpNooCfcURU3cSMmOELcGM08ROboo2gdw=";
    };

    nativeBuildInputs = [
      nodejs_22
      pnpmConfigHook
      pnpm_10
    ];

    buildPhase = ''
      runHook preBuild
      cp -r ${sietch-rune} public/rune
      pnpm exec vite build
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      cp -r dist "$out"
      runHook postInstall
    '';
  });

  mkSietch =
    {
      pname,
      withWebUi,
    }:
    rustPlatform.buildRustPackage {
      inherit pname version;
      src = rustWorkspaceSrc;

      cargoLock.lockFile = ../Cargo.lock;
      cargoBuildFlags = [
        "-p"
        "sietch-cli"
      ];

      # Full workspace tests require runtime restic/systemd/sockets; pure/daemon
      # tests run via `./scripts/gate.sh`.
      doCheck = false;

      nativeBuildInputs = [
        pkg-config
        rustPlatform.bindgenHook
      ];

      buildInputs = [
        aws-lc
        zstd
      ];

      SIETCH_PREBUILT_PLUGINS_DIR = "${sietch-plugins}";
      SIETCH_SKIP_WEB = lib.optionalString (!withWebUi) "1";

      # nixpkgs' cargoSetupHook forces system SQLite (`LIBSQLITE3_SYS_USE_PKG_CONFIG=1`),
      # which triggers bindgen/libclang and omits SQLite's `session` extension
      # required by `sietch-store` (ADR-0006). Use rusqlite's bundled SQLite.
      preBuild = ''
        export LIBSQLITE3_SYS_USE_PKG_CONFIG=0
      ''
      + lib.optionalString withWebUi ''
        rm -rf web/dist
        mkdir -p web
        cp -r ${sietch-web} web/dist
      '';

      postInstall = lib.optionalString withWebUi ''
        install -Dm644 dist/desktop/sietch.svg "$out/share/icons/hicolor/scalable/apps/sietch.svg"
        mkdir -p "$out/share/applications"
        substitute dist/desktop/sietch.desktop "$out/share/applications/sietch.desktop" \
          --replace-fail "/usr/bin/sietch" "$out/bin/sietch"
      '';

      inherit meta;
    };

  sietch = mkSietch {
    pname = "sietch";
    withWebUi = true;
  };

  sietch-headless = mkSietch {
    pname = "sietch-headless";
    withWebUi = false;
  };
in
{
  inherit
    sietch
    sietch-headless
    sietch-plugins
    sietch-wasm
    sietch-web
    ;
}
