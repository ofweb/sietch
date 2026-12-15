# Runs the sietch daemon for this user, as the same systemd user socket and
# service `sietch daemon install` sets up.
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
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      (lib.hm.assertions.assertPlatform "services.sietch" pkgs lib.platforms.linux)
    ];

    # Also puts the menu entry and icon in the profile.
    home.packages = [ cfg.package ];

    # The units the package ships, linked in where `sietch daemon install`
    # would write them, and enabled.
    xdg.configFile = {
      "systemd/user/sietch.socket".source = "${cfg.package}/lib/systemd/user/sietch.socket";
      "systemd/user/sietch.service".source = "${cfg.package}/lib/systemd/user/sietch.service";
      "systemd/user/sockets.target.wants/sietch.socket".source =
        "${cfg.package}/lib/systemd/user/sietch.socket";
      "systemd/user/default.target.wants/sietch.service".source =
        "${cfg.package}/lib/systemd/user/sietch.service";
    };
  };
}
