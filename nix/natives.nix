# Cross-compiled tessera-ffi natives, one drv per variant.
{ pkgs, craneLib }:
let
  inherit (pkgs) lib;
  llvm = pkgs.llvmPackages;
  mingw = pkgs.pkgsCross.mingw-ucrt-x86_64-llvm;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources ../native)
      ../native/tessera/captures
      # tessera/build.rs reads the minecraft version from here
      ../gradle/libs.versions.toml
    ];
  };

  inherit (craneLib.crateNameFromCargoToml { cargoToml = ../native/tessera-ffi/Cargo.toml; }) version;

  # clang + lld against a debian glibc 2.28 sysroot
  linuxCc =
    { triple, arch }:
    let
      sysroot = import ./sysroot.nix { inherit pkgs arch; };
    in
    pkgs.writeShellScript "${triple}-cc" ''
      exec ${llvm.clang-unwrapped}/bin/clang \
        --target=${triple} \
        --sysroot=${sysroot} \
        -resource-dir=${llvm.clang-unwrapped.lib}/lib/clang/${lib.versions.major llvm.clang-unwrapped.version} \
        --ld-path=${llvm.lld}/bin/ld.lld \
        "$@"
    '';

  # rust's aarch64-apple-darwin default, keeps C deps on the same floor
  macosMin = "11.0";

  # clang + ld64.lld against zig's bundled darwin headers and libSystem stub
  darwinCc = pkgs.writeShellScript "arm64-apple-macos-cc" ''
    exec ${llvm.clang-unwrapped}/bin/clang \
      --target=arm64-apple-macos${macosMin} \
      -isysroot ${import ./darwin-sysroot.nix { inherit pkgs; }} \
      -resource-dir=${llvm.clang-unwrapped.lib}/lib/clang/${lib.versions.major llvm.clang-unwrapped.version} \
      --ld-path=${llvm.lld}/bin/ld64.lld \
      -mlinker-version=1000 \
      "$@"
  '';

  glibcFloor = "2.28";
  linuxChecks = {
    imports = ''llvm-readelf -d "$lib" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' '';
    allowedImports = ''^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libgcc_s\.so\.1|ld-linux-(x86-64|aarch64)\.so\.[12])$'';
    # nothing may link against a glibc symbol newer than the floor
    extraCheck = ''
      newest=$(llvm-objdump -T "$lib" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)
      echo "newest glibc symbol: $newest"
      if [ "$(printf '%s\n${glibcFloor}\n' "$newest" | sort -V | tail -1)" != "${glibcFloor}" ]; then
        echo "error: needs glibc $newest, the floor is ${glibcFloor}"
        exit 1
      fi
    '';
  };

  toolchains = {
    "aarch64-apple-darwin" = {
      cc = darwinCc;
      linker = darwinCc;
      ar = "${llvm.bintools-unwrapped}/bin/llvm-ar";
      env.MACOSX_DEPLOYMENT_TARGET = macosMin;
      # first entry is the dylib's own install name
      imports = ''llvm-objdump --macho --dylibs-used "$lib" | tail -n +3 | sed 's/^[[:space:]]*//; s/ (compat.*//' '';
      allowedImports = ''^/usr/lib/(libSystem\.B|libiconv\.2)\.dylib$'';
      lib = "libtessera_ffi.dylib";
      ext = "dylib";
    };
    "x86_64-unknown-linux-gnu" = rec {
      cc = linuxCc {
        triple = "x86_64-linux-gnu";
        arch = "amd64";
      };
      linker = cc;
      ar = "${llvm.bintools-unwrapped}/bin/llvm-ar";
      inherit (linuxChecks) imports allowedImports extraCheck;
      lib = "libtessera_ffi.so";
      ext = "so";
    };
    "aarch64-unknown-linux-gnu" = rec {
      cc = linuxCc {
        triple = "aarch64-linux-gnu";
        arch = "arm64";
      };
      linker = cc;
      ar = "${llvm.bintools-unwrapped}/bin/llvm-ar";
      inherit (linuxChecks) imports allowedImports extraCheck;
      lib = "libtessera_ffi.so";
      ext = "so";
    };
    "x86_64-pc-windows-gnullvm" = rec {
      cc = "${mingw.stdenv.cc}/bin/x86_64-w64-mingw32-cc";
      linker = cc;
      ar = "${mingw.stdenv.cc.bintools}/bin/x86_64-w64-mingw32-ar";
      # raw-dylib imports (windows-sys etc.) need dlltool
      rustflags = [
        "-C dlltool=${mingw.stdenv.cc.bintools}/bin/x86_64-w64-mingw32-dlltool"
        # the nixpkgs clang wrapper appends its own -lunwind, which would resolve to
        # libunwind.dll.a so we switch to static lookup for everything after rust's args
        # (the remaining mingw system libs are import libraries either way).
        "-C link-arg=-Wl,-Bstatic"
      ];
      # only windows' own system dlls; e.g. libunwind.dll would fail to load on user machines
      imports = ''llvm-objdump -p "$lib" | sed -n 's/^[[:space:]]*DLL Name: //p' | tr A-Z a-z'';
      allowedImports = ''^(kernel32|ntdll|advapi32|bcryptprimitives|api-ms-win-[a-z0-9-]+)\.dll$'';
      lib = "tessera_ffi.dll";
      ext = "dll";
    };
  };

  variants = {
    linux-x86_64-v2 = {
      target = "x86_64-unknown-linux-gnu";
      cpu = "x86-64-v2";
    };
    linux-x86_64-v3 = {
      target = "x86_64-unknown-linux-gnu";
      cpu = "x86-64-v3";
    };
    linux-x86_64-v4 = {
      target = "x86_64-unknown-linux-gnu";
      cpu = "x86-64-v4";
    };
    linux-aarch_64 = {
      target = "aarch64-unknown-linux-gnu";
      cpu = null;
    };
    linux-aarch_64-sve = {
      target = "aarch64-unknown-linux-gnu";
      cpu = "neoverse-v1";
    };
    windows-x86_64-v2 = {
      target = "x86_64-pc-windows-gnullvm";
      cpu = "x86-64-v2";
    };
    windows-x86_64-v3 = {
      target = "x86_64-pc-windows-gnullvm";
      cpu = "x86-64-v3";
    };
    windows-x86_64-v4 = {
      target = "x86_64-pc-windows-gnullvm";
      cpu = "x86-64-v4";
    };
    osx-aarch_64 = {
      target = "aarch64-apple-darwin";
      cpu = "apple-m1";
    };
  };

  mkNative =
    variant:
    { target, cpu }:
    let
      tc = toolchains.${target};
      envTarget = builtins.replaceStrings [ "-" ] [ "_" ] target;
      args = {
        inherit src version;
        pname = "tessera-ffi-${variant}";
        strictDeps = true;
        cargoLock = ../native/Cargo.lock;
        cargoToml = ../native/Cargo.toml;
        # cargo workspace lives in native/, but gradle/ has the minecraft version build.rs reads
        postUnpack = ''
          cd $sourceRoot/native
          sourceRoot=.
        '';
        cargoExtraArgs = "--locked -p tessera-ffi --target ${target}";
        # build scripts and proc macros keep using the regular nix cc for the build host even with an explicit rust target
        RUSTFLAGS = lib.concatStringsSep " " (
          [ "-C linker=${tc.linker}" ]
          ++ tc.rustflags or [ ]
          ++ lib.optional (cpu != null) "-C target-cpu=${cpu}"
        );
        "CC_${envTarget}" = tc.cc;
        "AR_${envTarget}" = tc.ar;
        doCheck = false;
      }
      // tc.env or { };
    in
    craneLib.buildPackage (
      args
      // {
        cargoArtifacts = craneLib.buildDepsOnly args;
        nativeBuildInputs = [ llvm.bintools-unwrapped ];
        installPhaseCommand = ''
          mkdir -p $out
          lib=$out/tessera_ffi-${variant}.${tc.ext}
          cp target/${target}/release/${tc.lib} "$lib"

          # fail on anything users won't have
          imports=$(${tc.imports})
          echo "imports:" $imports
          if [ -z "$imports" ]; then
            echo "error: found no imports in $lib, the check itself is broken"
            exit 1
          fi
          unexpected=$(grep -Ev '${tc.allowedImports}' <<< "$imports" || true)
          if [ -n "$unexpected" ]; then
            echo "error: unexpected imports in $lib:"
            echo "$unexpected"
            exit 1
          fi
          ${tc.extraCheck or ""}
        '';
        dontFixup = true; # block strip & patchelf
      }
    );
in
lib.mapAttrs mkNative variants
