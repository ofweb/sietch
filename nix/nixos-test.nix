# `nix flake check`: a NixOS machine with the module on, where a user's
# `sietch status` starts the daemon through its socket.
self: {
  name = "sietch";

  nodes.machine = {
    imports = [ self.nixosModules.default ];
    services.sietch.enable = true;
    # Lingering starts alice's systemd user manager at boot, so there's no
    # need to log in.
    services.sietch.backUpWhileLoggedOut = [ "alice" ];
    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
    };
  };

  testScript = ''
    machine.wait_for_unit("user@1000.service")

    def as_alice(command):
        return machine.succeed(
            f"su - alice -c 'XDG_RUNTIME_DIR=/run/user/1000 {command}'"
        )

    machine.wait_until_succeeds(
        "su - alice -c 'XDG_RUNTIME_DIR=/run/user/1000 systemctl --user is-active sietch.socket'"
    )
    as_alice("sietch status")
    as_alice("systemctl --user is-active sietch.service")
    # The units are NixOS's, in /etc/systemd/user, and its binary: `sietch
    # doctor` sees them instead of offering to install its own.
    import json
    systemd = json.loads(as_alice("sietch doctor --json"))["systemd"]
    print(systemd)
    assert systemd["exec_start_matches"] is True, systemd
    assert systemd["desktop_installed"] is True, systemd
  '';
}
