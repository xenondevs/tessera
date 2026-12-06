# Minimal macOS sysroot: headers and the libSystem text stub that zig bundles (real sdk is proprietary)
{ pkgs }:
let
  libc = "${pkgs.zig.src}/lib/libc";

  # the libc crate always links -liconv on apple targets. Nothing calls into it, so a stub
  # without symbols is enough (a real use would fail to link instead of silently passing)
  iconvStub = pkgs.writeText "libiconv.tbd" ''
    --- !tapi-tbd
    tbd-version:     4
    targets:         [ arm64-macos ]
    install-name:    '/usr/lib/libiconv.2.dylib'
    current-version: 7
    compatibility-version: 7
    ...
  '';
in
pkgs.runCommand "darwin-sysroot-zig-${pkgs.zig.version}" { nativeBuildInputs = [ pkgs.jq ]; } ''
  mkdir -p $out/usr/lib
  # zig's SDKSettings.json only has "Version", which clang refuses to parse
  jq '{CanonicalName: "macosx\(.Version)", Version, MaximumDeploymentTarget: "\(.Version).99"}' \
    ${libc}/darwin/SDKSettings.json > $out/SDKSettings.json
  cp -r ${libc}/include/any-darwin-any $out/usr/include
  cp ${libc}/darwin/libSystem.tbd $out/usr/lib/
  # libc, libm and libpthread are re-exported parts of libSystem on macOS
  for lib in c m pthread; do
    ln -s libSystem.tbd $out/usr/lib/lib$lib.tbd
  done
  cp ${iconvStub} $out/usr/lib/libiconv.tbd
''
