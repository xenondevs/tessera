{ lib, craneLib }:
{
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources ../native)
      ../native/tessera/captures
      ../native/tessera/tests
      # tessera/build.rs reads the minecraft version from here
      ../gradle/libs.versions.toml
    ];
  };

  inherit (craneLib.crateNameFromCargoToml { cargoToml = ../native/tessera-ffi/Cargo.toml; }) version;

  strictDeps = true;
  cargoLock = ../native/Cargo.lock;
  cargoToml = ../native/Cargo.toml;
  # cargo workspace lives in native/, but gradle/ has the minecraft version build.rs reads
  postUnpack = ''
    cd $sourceRoot/native
    sourceRoot=.
  '';
}
