# Clippy and tests for the build host, sharing one dependency build so CI can cache both.
{ pkgs, craneLib }:
let
  common = import ./common.nix { inherit (pkgs) lib; inherit craneLib; };

  args = common // {
    pname = "tessera";
    cargoExtraArgs = "--locked -p tessera -p tessera-ffi";
    CARGO_PROFILE = "dev";
  };

  cargoArtifacts = craneLib.buildDepsOnly args;
in
{
  clippy = craneLib.cargoClippy (args // { inherit cargoArtifacts; });
  test = craneLib.cargoTest (args // { inherit cargoArtifacts; });
}
