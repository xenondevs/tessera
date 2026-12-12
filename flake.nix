{
  description = "Tessera";

  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixos-unstable/nixexprs.tar.zst";
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    attic = {
      url = "github:ByteZ1337/attic/feat/upload-in-parts";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.nixpkgs-stable.follows = "nixpkgs";
      inputs.crane.follows = "crane";
    };
  };

  outputs =
    {
      nixpkgs,
      crane,
      rust-overlay,
      attic,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      inherit (pkgs) lib;

      rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      crossToolchain = rustToolchain.override {
        targets = [
          "x86_64-unknown-linux-gnu"
          "aarch64-unknown-linux-gnu"
          "x86_64-pc-windows-gnullvm"
          "aarch64-apple-darwin"
        ];
      };
      craneLib = (crane.mkLib pkgs).overrideToolchain (_: crossToolchain);

      natives = import ./nix/natives.nix { inherit pkgs craneLib; };
      checks = import ./nix/checks.nix {
        inherit pkgs;
        craneLib = (crane.mkLib pkgs).overrideToolchain (_: rustToolchain.override { extensions = [ "clippy" ]; });
      };

      tools = {
        jdk = pkgs.temurin-bin-25;
        inherit (pkgs) nushell cosign cargo-deny;
        attic = attic.packages.${system}.attic-client;
      };
    in
    {
      packages.${system} = natives // {
        default = pkgs.symlinkJoin {
          name = "tessera-natives";
          paths = lib.attrValues natives;
        };
      };

      checks.${system} = checks;

      legacyPackages.${system} = { inherit tools; };

      apps.${system}.bump = {
        type = "app";
        program = lib.getExe (
          pkgs.writeShellApplication {
            name = "bump";
            runtimeInputs = [
              tools.nushell
              pkgs.git
              rustToolchain
            ];
            text = ''
              cd "$(git rev-parse --show-toplevel)"
              exec nu --no-config-file ${./.github/scripts/bump.nu} "$@"
            '';
          }
        );
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = [
          (rustToolchain.override {
            extensions = [
              "clippy"
              "rust-src"
              "rust-analyzer"
            ];
          })
        ]
        ++ lib.attrValues (removeAttrs tools [ "attic" ]);
      };
    };
}
