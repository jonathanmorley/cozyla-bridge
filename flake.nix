{
  description = "Cozyla display read-only bridge CLI";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = nixpkgs.legacyPackages.${system};
        bridge = pkgs.rustPlatform.buildRustPackage {
          pname = "cozyla-bridge";
          version = "1.0.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = [pkgs.pkg-config];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.openssl];
          meta = {
            description = "Read Cozyla calendar, groceries and chores over its REST API";
            homepage = "https://github.com/jonathanmorley/cozyla-bridge";
            license = pkgs.lib.licenses.mit;
            mainProgram = "cozyla-bridge";
            platforms = ["x86_64-linux" "aarch64-darwin"];
          };
        };
      in {
        packages.default = bridge;
        apps.default = {
          type = "app";
          program = "${bridge}/bin/cozyla-bridge";
        };
        devShells.default = pkgs.mkShell {
          nativeBuildInputs = [pkgs.cargo pkgs.rustc pkgs.pkg-config];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.openssl];
        };
      }
    );
}
