{
  description = "Custard Fish: a voice desktop assistant for Wayland desktops";

  # Try it:     nix run github:ManofJELLO/custard-fish#fscd
  # Install:    nix profile add github:ManofJELLO/custard-fish
  # Or add this flake as an input and use packages.<system>.default, the
  # overlay (pkgs.custard-fish) or homeManagerModules.default
  # (programs.custard-fish.enable = true).
  # Then, as on any system: fsc fetch-models, fscd, fsc setup-keys.

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: rec {
        custard-fish = pkgs.callPackage ./nix/package.nix { };
        default = custard-fish;
        fishsticks-and-custard = custard-fish; # its name up to 0.31
      });

      apps = forAll (
        pkgs:
        let
          pkg = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        in
        {
          fscd = {
            type = "app";
            program = "${pkg}/bin/fscd";
            meta.description = "The assistant (tray, popup, voice)";
          };
          fsc = {
            type = "app";
            program = "${pkg}/bin/fsc";
            meta.description = "Command line for the running assistant";
          };
          default = self.apps.${pkgs.stdenv.hostPlatform.system}.fscd;
        }
      );

      overlays.default = final: _prev: {
        custard-fish = final.callPackage ./nix/package.nix { };
        fishsticks-and-custard = final.custard-fish; # its name up to 0.31
      };

      homeManagerModules.default = import ./nix/home-manager.nix self;

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
