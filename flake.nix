{
  description = "Lilt - lightweight native Rust application launcher for Wayland and X11";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        rec {
          lilt = pkgs.callPackage ./packaging/nix/package.nix { };
          lilt-wayland-only = pkgs.callPackage ./packaging/nix/package.nix {
            waylandOnly = true;
          };
          default = lilt;
        }
      );

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.lilt}/bin/lilt";
        };
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              rustc
              rustfmt
              clippy
              pkg-config
              libxkbcommon
              xkeyboard_config
              fontconfig
              librsvg
              glib
              dbus
              desktop-file-utils
              xorg.xrandr
              xclip
            ];
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.libxkbcommon ];
          };
        }
      );
    };
}
