# Home Manager module: installs Custard Fish and can start fscd with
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
  cfg = config.programs.custard-fish;
in
{
  # Its name up to 0.31.
  imports = [ (lib.mkRenamedOptionModule [ "programs" "fishsticks-and-custard" ] [ "programs" "custard-fish" ]) ];

  options.programs.custard-fish = {
    enable = lib.mkEnableOption "Custard Fish, the voice desktop assistant";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "custard-fish.packages.\${system}.default";
      description = "The package to use.";
    };

    autostart = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Start fscd with your graphical session, as a systemd user service.
        Your desktop must start graphical-session.target and pass
        WAYLAND_DISPLAY to systemd: GNOME, KDE and COSMIC do, as do
        Hyprland, Sway and niri when started through uwsm, niri-session or
        Home Manager's own modules for them. Leave it off if your desktop's
        own config starts fscd (for example after `fsc autostart on`).
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    systemd.user.services.fscd = lib.mkIf cfg.autostart {
      Unit = {
        Description = "Custard Fish voice assistant";
        PartOf = [ "graphical-session.target" ];
        After = [ "graphical-session.target" ];
        # fscd needs the Wayland session; without it, it would only fail.
        ConditionEnvironment = "WAYLAND_DISPLAY";
        # If it keeps failing anyway, stop retrying after three tries a minute.
        StartLimitIntervalSec = 60;
        StartLimitBurst = 3;
      };
      Service = {
        # Tells fscd it was started at login: if something else started it
        # already, this copy stops quietly instead of opening the popup.
        Environment = [ "FSC_AUTOSTART=1" ];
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
