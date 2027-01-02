flake:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.sietch;
  tomlFormat = pkgs.formats.toml { };
  hasSettings = cfg.settings != { };
  settingsFile = tomlFormat.generate "sietch-nixos.toml" cfg.settings;
  defaultPackage = flake.packages.${pkgs.stdenv.hostPlatform.system}.sietch;

  # Wrapper installed into systemPackages when `wrapCli` is enabled so running
  # `sietch status` or `sietch ui` over SSH talks directly to the system daemon
  # without manually exporting SIETCH_* / XDG_RUNTIME_DIR.
  cliWrapper = pkgs.writeShellScriptBin "sietch" ''
    export SIETCH_CONFIG_DIR="''${SIETCH_CONFIG_DIR:-${toString cfg.configDir}}"
    export SIETCH_HOME="''${SIETCH_HOME:-${toString cfg.dataDir}}"
    export XDG_RUNTIME_DIR="/run"
    exec ${lib.getExe cfg.package} "$@"
  '';
in
{
  options.services.sietch = {
    enable = lib.mkEnableOption "sietch backup daemon";

    package = lib.mkOption {
      type = lib.types.package;
      default = defaultPackage;
      defaultText = lib.literalExpression "inputs.sietch.packages.\${pkgs.stdenv.hostPlatform.system}.sietch";
      description = ''
        The sietch package to run. Use `sietch-headless` from the flake if you
        do not want the embedded web UI.
      '';
    };

    user = lib.mkOption {
      type = lib.types.str;
      default = "sietch";
      description = "User account under which the sietch daemon runs.";
    };

    group = lib.mkOption {
      type = lib.types.str;
      default = "sietch";
      description = "Group under which the sietch daemon runs and owns its IPC socket.";
    };

    createUser = lib.mkOption {
      type = lib.types.bool;
      default = cfg.user == "sietch";
      defaultText = lib.literalExpression ''config.services.sietch.user == "sietch"'';
      description = "Whether to create the dedicated system user and group automatically.";
    };

    supplementaryGroups = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "media" "nas" ];
      description = ''
        Additional groups for the daemon service (for example, to grant read
        access to folders you want to back up).
      '';
    };

    dataDir = lib.mkOption {
      type = lib.types.path;
      default = "/var/lib/sietch";
      description = ''
        Directory for sietch runtime state (`local.db`, `shared.db`,
        `credentials/`), passed as `SIETCH_HOME`.
      '';
    };

    configDir = lib.mkOption {
      type = lib.types.path;
      default = "/var/lib/sietch/config";
      description = ''
        Writable directory holding `sietch.toml`, `conf.d/`, `device.key`, and
        `.history/`, passed as `SIETCH_CONFIG_DIR`.
      '';
    };

    homeDir = lib.mkOption {
      type = lib.types.path;
      default = cfg.dataDir;
      defaultText = lib.literalExpression "config.services.sietch.dataDir";
      description = "Value of `HOME` for the daemon (what `~` expands to in rules).";
    };

    uiListen = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:7457";
      description = ''
        Loopback address and port for the embedded web UI (`SIETCH_UI_LISTEN`).
        Sietch enforces loopback `Host`/`Origin` headers; reach it remotely over
        an SSH tunnel (`ssh -L 7457:127.0.0.1:7457 <host>`).
      '';
    };

    settings = lib.mkOption {
      type = tomlFormat.type;
      default = { };
      example = lib.literalExpression ''
        {
          notify.desktop = false;
          destination.nas = {
            plugin = "local";
            path = "/mnt/backups/sietch";
          };
          plan.server-daily = {
            destination = "nas";
            schedule = "daily 03:00";
            retention = {
              daily = 14;
              weekly = 8;
              monthly = 12;
            };
          };
        }
      '';
      description = ''
        Optional declarative sietch configuration written to
        `''${configDir}/conf.d/nixos.toml`. `sietch.toml` and `device.key` remain
        writable so `sietch join`, CLI commands, and the web UI keep working.
      '';
    };

    environmentFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      example = "/run/secrets/sietch.env";
      description = ''
        Optional systemd `EnvironmentFile` (e.g. from sops-nix or agenix) for
        `env://` secrets or `OP_SERVICE_ACCOUNT_TOKEN`.
      '';
    };

    loadCredentials = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "b2-key:/run/secrets/b2-app-key" ];
      description = ''
        Systemd `LoadCredential=` entries, readable in sietch config as
        `systemd-creds://<name>`.
      '';
    };

    loadCredentialsEncrypted = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "b2-key:/etc/credstore.encrypted/sietch-b2-key" ];
      description = ''
        Systemd `LoadCredentialEncrypted=` entries, readable in sietch config as
        `systemd-creds://<name>`.
      '';
    };

    extraPackages = lib.mkOption {
      type = lib.types.listOf lib.types.package;
      default = [ ];
      example = lib.literalExpression "[ pkgs._1password-cli pkgs.restic ]";
      description = ''
        Extra packages added to the daemon's `PATH` (for example,
        `pkgs._1password-cli` for `op://` secrets).
      '';
    };

    installCli = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Whether to install `sietch` into `environment.systemPackages`.";
    };

    wrapCli = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        When `installCli` is enabled, wrap `sietch` so CLI invocations target
        this system daemon by default (`SIETCH_CONFIG_DIR`, `SIETCH_HOME`, and
        `/run/sietch/sietch.sock`). Add admin users to `services.sietch.group`
        to run `sietch` without `sudo`.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    users.users = lib.mkIf cfg.createUser {
      ${cfg.user} = {
        isSystemUser = true;
        group = cfg.group;
        home = toString cfg.homeDir;
        description = "sietch backup daemon";
      };
    };

    users.groups = lib.mkIf cfg.createUser {
      ${cfg.group} = { };
    };

    environment.systemPackages = lib.mkIf cfg.installCli [
      (if cfg.wrapCli then cliWrapper else cfg.package)
    ];

    systemd.tmpfiles.rules = [
      # The socket must stay reachable while the service is stopped.
      "d /run/sietch 0750 root ${cfg.group} - -"
      "d '${toString cfg.dataDir}' 0750 ${cfg.user} ${cfg.group} - -"
      "d '${toString cfg.configDir}' 0750 ${cfg.user} ${cfg.group} - -"
      "d '${toString cfg.configDir}/conf.d' 0750 ${cfg.user} ${cfg.group} - -"
    ];

    systemd.sockets.sietch = {
      description = "sietch backups: the daemon's socket";
      wantedBy = [ "sockets.target" ];
      socketConfig = {
        ListenStream = "/run/sietch/sietch.sock";
        SocketUser = cfg.user;
        SocketGroup = cfg.group;
        SocketMode = "0660";
        DirectoryMode = "0750";
      };
    };

    systemd.services.sietch = {
      description = "sietch backups";
      requires = [ "sietch.socket" ];
      after = [
        "sietch.socket"
        "network-online.target"
      ];
      wants = [ "network-online.target" ];
      wantedBy = [ "multi-user.target" ];

      path = [ pkgs.systemd ] ++ cfg.extraPackages;

      environment = {
        HOME = toString cfg.homeDir;
        SIETCH_CONFIG_DIR = toString cfg.configDir;
        SIETCH_HOME = toString cfg.dataDir;
        XDG_RUNTIME_DIR = "/run";
        SIETCH_UI_LISTEN = cfg.uiListen;
      };

      preStart = ''
        mkdir -p ${lib.escapeShellArg "${toString cfg.configDir}/conf.d"}
        managed=${lib.escapeShellArg "${toString cfg.configDir}/conf.d/nixos.toml"}
        if [ -L "$managed" ]; then
          case "$(readlink "$managed")" in
            /nix/store/*-sietch-nixos.toml) ${if hasSettings then ":" else ''rm -- "$managed"''} ;;
            *) ${if hasSettings then ''echo "Refusing to replace $managed" >&2; exit 1'' else ":"} ;;
          esac
        fi
        ${lib.optionalString hasSettings ''
          if [ -e "$managed" ] && [ ! -L "$managed" ]; then
            echo "Move $managed aside before enabling services.sietch.settings" >&2
            exit 1
          fi
          ln -sfnT ${lib.escapeShellArg settingsFile} "$managed"
        ''}
      '';

      serviceConfig = {
        Type = "notify";
        ExecStart = "${lib.getExe cfg.package} daemon run";
        User = cfg.user;
        Group = cfg.group;
        SupplementaryGroups = cfg.supplementaryGroups;
        WatchdogSec = 120;
        Restart = "on-failure";
        RestartSec = 5;
        Nice = 10;
        IOSchedulingClass = "idle";
        StateDirectory = lib.mkIf (cfg.dataDir == "/var/lib/sietch") "sietch";
        EnvironmentFile = lib.mkIf (cfg.environmentFile != null) cfg.environmentFile;
        LoadCredential = cfg.loadCredentials;
        LoadCredentialEncrypted = cfg.loadCredentialsEncrypted;
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectControlGroups = true;
      };
    };
  };
}
