# glibc 2.28 sysroot assembled from Debian 10, to support old Linux hosts
{ pkgs, arch }:
let
  inherit (pkgs) lib;
  archive = "https://archive.debian.org";
  debs = {
    amd64 = [
      {
        path = "debian-security/pool/updates/main/g/glibc/libc6_2.28-10+deb10u4_amd64.deb";
        sha256 = "80b59743f7b47f0644d211d56918851404e66ab7fbba17e60e90664c12fc5822";
      }
      {
        path = "debian-security/pool/updates/main/g/glibc/libc6-dev_2.28-10+deb10u4_amd64.deb";
        sha256 = "d759a8102b932dc51e3a25b8cc3b91f3718adda774b0c42b431117662b4750cc";
      }
      {
        path = "debian-security/pool/updates/main/l/linux/linux-libc-dev_4.19.316-1_amd64.deb";
        sha256 = "fde95d52b753e7b9b372d22b5c7154b31bea3b9d63239ef0c40655da94c141a3";
      }
      {
        path = "debian/pool/main/g/gcc-8/libgcc-8-dev_8.3.0-6_amd64.deb";
        sha256 = "a52d5216858c7185bc245e52ad95a6ad515d087bc25e8556df06c5626b41a837";
      }
      {
        path = "debian/pool/main/g/gcc-8/libgcc1_8.3.0-6_amd64.deb";
        sha256 = "b1bb7611f3372732889d502cb1d09fe572b5fbb5288a4a8b1ed0363fecc3555a";
      }
    ];
    arm64 = [
      {
        path = "debian-security/pool/updates/main/g/glibc/libc6_2.28-10+deb10u4_arm64.deb";
        sha256 = "299556e1d1bf80617b417c82521f1f0bcb111933c40016fbe8a303b73e6a6a22";
      }
      {
        path = "debian-security/pool/updates/main/g/glibc/libc6-dev_2.28-10+deb10u4_arm64.deb";
        sha256 = "353477d4bf9f766826231b30fde1a5941f177a4c5f27a60def988aaaca3c8437";
      }
      {
        path = "debian-security/pool/updates/main/l/linux/linux-libc-dev_4.19.316-1_arm64.deb";
        sha256 = "c2d6fd3aa183084a070de1c102d48f718428c1ea8161f950ff68337577d46869";
      }
      {
        path = "debian/pool/main/g/gcc-8/libgcc-8-dev_8.3.0-6_arm64.deb";
        sha256 = "d8385c0106d4ac559ada75b162aecb9d507a67da3ac8742eb32258f501d07c7e";
      }
      {
        path = "debian/pool/main/g/gcc-8/libgcc1_8.3.0-6_arm64.deb";
        sha256 = "2851ac25d12958586c035de5ec4f2fc17272dec48f776dd0dd24c62f62674fd9";
      }
    ];
  };
  fetch =
    d:
    pkgs.fetchurl {
      url = "${archive}/${d.path}";
      inherit (d) sha256;
    };
in
# doesnt have a fixup phase, so this prevents nixpkgs from patching the debian binaries
pkgs.runCommand "debian-buster-sysroot-${arch}" { nativeBuildInputs = [ pkgs.dpkg ]; } ''
  mkdir -p $out
  ${lib.concatMapStrings (d: "dpkg-deb -x ${fetch d} $out\n") debs.${arch}}

  # debian ships absolute symlinks (libm.so -> /lib/...), which would escape the sysroot
  find $out -type l | while read -r link; do
    target=$(readlink "$link")
    case "$target" in
      /*) ln -sfn --relative "$out$target" "$link" ;;
    esac
  done
''
