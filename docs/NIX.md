# FreeBV on NixOS and Nix

The repository is a flake with:

| Output | What it is |
|---|---|
| `packages.<system>.default` (`freebv`) | The viewer, wrapped with its run-time libraries and the nixpkgs pdfium |
| `nixosModules.default` | `programs.freebv.enable` for NixOS |
| `homeManagerModules.default` | `programs.freebv.enable` for Home Manager |
| `overlays.default` | Adds `pkgs.freebv` |
| `devShells.<system>.default` | The development shell from `shell.nix` |

Supported systems: `x86_64-linux`, `aarch64-linux`. CI builds the flake on
every change to the Nix files or `Cargo.lock` (`.github/workflows/nix.yml`).

Nix builds set `FREEBV_PACKAGED=nix`, so the app only tells you about new
versions instead of updating itself; update through your flake.

## Guide

`scripts/install.sh` prints this on NixOS (`install.sh --nix-guide` anywhere):

```text
FreeBV on NixOS is installed through your Nix configuration, not this script.
The repository has a flake (flake.nix) with a package, a NixOS module and a
Home Manager module.

1. Add FreeBV as an input in /etc/nixos/flake.nix (or your config flake):

     inputs.freebv = {
       url = "github:MMorokk/FreeBV";
       inputs.nixpkgs.follows = "nixpkgs";
     };

2. Pass it to your system and enable it:

     outputs = { nixpkgs, freebv, ... }: {
       nixosConfigurations.<your-host> = nixpkgs.lib.nixosSystem {
         modules = [
           ./configuration.nix
           freebv.nixosModules.default
           { programs.freebv.enable = true; }
         ];
       };
     };

   Or, without the module, in configuration.nix (with freebv in specialArgs):

     environment.systemPackages = [ freebv.packages.${pkgs.system}.default ];

   Home Manager users: import freebv.homeManagerModules.default and set
   programs.freebv.enable = true.

3. Rebuild:

     sudo nixos-rebuild switch --flake /etc/nixos#<your-host>

Just trying it out:   nix run github:MMorokk/FreeBV
Install for your user: nix profile install github:MMorokk/FreeBV
Development shell:    nix develop   (in a clone; or nix-shell with shell.nix)

While the repository is private, Nix needs a GitHub token to fetch it. Add to
~/.config/nix/nix.conf:   access-tokens = github.com=<your token>
or use url = "git+ssh://git@github.com/MMorokk/FreeBV" in step 1.

Updates: nix flake update freebv, then rebuild.
```
