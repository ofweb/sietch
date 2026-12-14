# Runs the sietch daemon for every user who logs in, as the same systemd
# user socket and service `sietch daemon install` sets up.
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.sietch;
in
{
  options.services.sietch = {
    enable = lib.mkEnableOption "sietch, backups for a household's computers";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.sietch;
      defaultText = lib.literalExpression "sietch.packages.\${system}.sietch";
      description = "The sietch package to use.";
    };

    backUpWhileLoggedOut = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "alice" ];
      description = ''
        Users whose daemon keeps running, and backing up on schedule, while
        they're logged out. This turns on systemd's lingering for them, as
        `loginctl enable-linger` does.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];

    # The units the package ships, enabled for every user: a command like
    # `sietch status` starts the daemon through the socket.
    systemd.packages = [ cfg.package ];
    systemd.user.sockets.sietch.wantedBy = [ "sockets.target" ];
    systemd.user.services.sietch.wantedBy = [ "default.target" ];

    users.users = lib.genAttrs cfg.backUpWhileLoggedOut (_: {
      linger = true;
    });
  };
}
