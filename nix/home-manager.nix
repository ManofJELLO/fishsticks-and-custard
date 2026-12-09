# Home Manager module: installs Fishsticks & Custard and can start fscd with
# your desktop session. It leaves ~/.config/fsc/config.toml alone, because
# the app writes to it (an ALWAYS answer or a menu choice is saved there).
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.fishsticks-and-custard;
in
{
  options.programs.fishsticks-and-custard = {
    enable = lib.mkEnableOption "Fishsticks & Custard, the voice desktop assistant";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "fishsticks-and-custard.packages.\${system}.default";
      description = "The package to use.";
    };

    autostart = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Start fscd with your graphical session, as a systemd user service.
        Leave it off if your desktop's own config starts it (for example
        after `fsc autostart on`), so it doesn't start twice.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    systemd.user.services.fscd = lib.mkIf cfg.autostart {
      Unit = {
        Description = "Fishsticks & Custard voice assistant";
        PartOf = [ "graphical-session.target" ];
        After = [ "graphical-session.target" ];
      };
      Service = {
        # Through a login shell, so fscd gets the PATH your profile sets up
        # and finds the agents (claude, codex-acp, ...) installed there.
        ExecStart = "${pkgs.bash}/bin/bash -lc 'exec ${lib.getExe' cfg.package "fscd"}'";
        Restart = "on-failure";
        RestartSec = 5;
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
