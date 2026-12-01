{
  description = "FreeBV, a free and open source PCB boardview viewer";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: rec {
        freebv = pkgs.callPackage ./packaging/nix/package.nix { };
        default = freebv;
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.freebv}/bin/freebv";
        };
      });

      devShells = forAllSystems (pkgs: {
        default = import ./shell.nix { inherit pkgs; };
      });

      overlays.default = final: _prev: {
        freebv = final.callPackage ./packaging/nix/package.nix { };
      };

      # NixOS: imports = [ freebv.nixosModules.default ]; programs.freebv.enable = true;
      nixosModules.default =
        { config, lib, pkgs, ... }:
        {
          options.programs.freebv.enable = lib.mkEnableOption "FreeBV, the PCB boardview viewer";
          config = lib.mkIf config.programs.freebv.enable {
            environment.systemPackages = [ self.packages.${pkgs.stdenv.hostPlatform.system}.freebv ];
          };
        };

      # Home Manager: imports = [ freebv.homeManagerModules.default ]; programs.freebv.enable = true;
      homeManagerModules.default =
        { config, lib, pkgs, ... }:
        {
          options.programs.freebv.enable = lib.mkEnableOption "FreeBV, the PCB boardview viewer";
          config = lib.mkIf config.programs.freebv.enable {
            home.packages = [ self.packages.${pkgs.stdenv.hostPlatform.system}.freebv ];
          };
        };
    };
}
