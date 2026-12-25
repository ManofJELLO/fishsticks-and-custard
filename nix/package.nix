# Fishsticks & Custard for Nix. Built by flake.nix; see its comments for use.
{
  lib,
  stdenv,
  runtimeShell,
  rustPlatform,
  fetchurl,
  xz,
  pkg-config,
  cmake,
  shaderc,
  qt6,
  kdePackages,
  wayland,
  alsa-lib,
  aws-lc,
  pipewire,
  vulkan-loader,
  vulkan-headers,
  espeak-ng,
  pcaudiolib,
  sonic,
  grim,
  slurp,
  wl-clipboard,
  wtype,
  libnotify,
}:

let
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  # The ort crate links a prebuilt ONNX Runtime (for the voice-activity
  # model), downloading it during the build, which Nix's sandbox forbids. So
  # fetch the very file it would, and lay it out the way its cache does: it
  # then finds it there and downloads nothing. When Cargo.lock moves to a new
  # ort-sys, take the URL and hash for the new version from its
  # build/download/dist.tsv (the "none" rows).
  ortTarget = stdenv.hostPlatform.rust.rustcTarget;
  ortDist =
    {
      x86_64-unknown-linux-gnu = {
        url = "https://cdn.pyke.io/0/pyke:ort-rs/ms@1.31.0/x86_64-unknown-linux-gnu.tar.lzma2";
        hash = "02aac0d3b4927026292088986d7a377c657c88761b1c068be217a67b35447678";
      };
      aarch64-unknown-linux-gnu = {
        url = "https://cdn.pyke.io/0/pyke:ort-rs/ms@1.31.0/aarch64-unknown-linux-gnu.tar.lzma2";
        hash = "380c1b63eedf5671e7b39e4aa0f6c377ecc351c3a7b01ae708a707e73fb54709";
      };
    }
    .${ortTarget} or (throw "fishsticks-and-custard: no ONNX Runtime build for ${ortTarget}");
  ortCache = stdenv.mkDerivation {
    pname = "ort-prebuilt";
    version = "1.31.0";
    src = fetchurl {
      inherit (ortDist) url;
      sha256 = ortDist.hash;
    };
    nativeBuildInputs = [ xz ];
    dontUnpack = true;
    # A raw LZMA2 stream (64 MiB dictionary) around a plain tar.
    installPhase = ''
      dir=$out/dfbin/${ortTarget}/${ortDist.hash}
      mkdir -p $dir
      xz --decompress --stdout --format=raw --lzma2=dict=64MiB $src | tar -x -C $dir
      test -f $dir/libonnxruntime.a
    '';
  };

  # cxx-qt asks qmake where Qt's tools, headers and libraries are. Nix keeps
  # each Qt module in its own folder, so give it one merged Qt to ask. It's
  # only for building: postFixup points the programs at the modules' own
  # libraries, as the merged one brings all of Qt's headers and tools along.
  qtModules = [
    qt6.qtbase
    qt6.qtdeclarative
    qt6.qtwayland
  ];
  qtEnv = qt6.env "fsc-qt-${qt6.qtbase.version}" [
    qt6.qtdeclarative
    qt6.qtwayland
  ];
  # What Qt's wrapper and qtWrapperArgs set for fscd alone (PATH only gains
  # fallbacks at its end, so it stays as it is for the programs fscd starts).
  launcherVars = [
    "QT_PLUGIN_PATH"
    "NIXPKGS_QT6_QML_IMPORT_PATH"
    "XDG_DATA_DIRS"
    "XDG_CONFIG_DIRS"
    "ALSA_PLUGIN_DIR"
    "PIPER_ESPEAKNG_DATA_DIRECTORY"
  ];

  # espeak-ng's phoneme data, for Piper's voices. Without MBROLA, which the
  # app never uses and which would bring about 640 MB of voices along.
  espeak = espeak-ng.override { mbrolaSupport = false; };
in
rustPlatform.buildRustPackage {
  pname = "fishsticks-and-custard";
  inherit version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../packaging
      ../voice-home
      ../server/reports/example.json # a test of fsc-core's reads it
      ../README.md
      ../LICENSE
      ../THIRD-PARTY.md
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  cargoBuildFlags = [
    "-p"
    "fsc-app"
    "-p"
    "fsc-cli"
  ];
  # The same tests the Arch package runs.
  cargoTestFlags = [
    "-p"
    "fsc-core"
  ];
  preCheck = ''
    export HOME=$TMPDIR
  '';

  nativeBuildInputs = [
    pkg-config
    cmake
    shaderc # glslc, for whisper.cpp's Vulkan shaders
    rustPlatform.bindgenHook
    qt6.wrapQtAppsHook
  ];
  buildInputs = qtModules ++ [
    kdePackages.layer-shell-qt
    wayland
    alsa-lib
    aws-lc # TLS for downloads; nixpkgs has aws-lc-sys use the system's
    pipewire
    vulkan-loader
    vulkan-headers
    espeak
    pcaudiolib
    sonic
  ];

  # CMake is for the crates' build scripts, not this package.
  dontUseCmakeConfigure = true;

  # QMAKE here rather than in env: qtbase's setup hook sets it to its own.
  # The C++ builds (whisper.cpp, espeak-ng, aws-lc) run side by side inside
  # cargo's jobs and each starts its own compilers: keep each to the cores
  # Nix gave this build, and at most 4, or memory runs out.
  preBuild = ''
    export QMAKE=${qtEnv}/bin/qmake
    export CMAKE_BUILD_PARALLEL_LEVEL=$(( NIX_BUILD_CORES < 4 ? NIX_BUILD_CORES : 4 ))
  '';

  env = {
    ORT_CACHE_DIR = "${ortCache}";
  }
  # On ARM, gold crashed linking fscd once the end-of-turn model was built in
  # ("internal error in update_erratum_insn", binutils 2.46): GNU ld instead.
  // lib.optionalAttrs stdenv.hostPlatform.isAarch64 {
    RUSTFLAGS = "-C link-arg=-fuse-ld=bfd";
  };

  qtWrapperArgs = [
    "--set-default PIPER_ESPEAKNG_DATA_DIRECTORY ${espeak}/share"
    # Nix's ALSA looks for plugins beside itself, so on other distributions
    # their config's PipeWire plugin isn't found and the mic fails. (NixOS's
    # config names the plugin by its full path, so this changes nothing there.)
    "--set-default ALSA_PLUGIN_DIR ${lib.getLib pipewire}/lib/alsa-lib"
    # Microphones (pw-dump), screenshots, screen picking, selected text,
    # typing dictation and notifications. After the user's own PATH, so
    # theirs come first.
    "--suffix PATH : ${
      lib.makeBinPath [
        pipewire
        grim
        slurp
        wl-clipboard
        wtype
        libnotify
      ]
    }"
  ];

  # Only fscd is a Qt program. fsc isn't, and runs desktop tools (some of
  # them Qt programs) that shouldn't get this Qt's plugin paths.
  dontWrapQtApps = true;

  postFixup = ''
    merged=${qtEnv}/lib
    modules=${lib.makeLibraryPath qtModules}
    for f in $out/bin/fscd $out/bin/fsc; do
      rpath=$(patchelf --print-rpath $f)
      patchelf --set-rpath "''${rpath//"$merged"/"$modules"}" $f
    done

    # fscd: the program itself stays in bin/ (it finds fsc beside it), Qt's
    # wrapper around it, and in front a launcher that notes what that
    # wrapper changes, for the programs fscd starts.
    mv $out/bin/fscd $out/bin/.fscd-wrapped
    makeQtWrapper $out/bin/.fscd-wrapped $out/bin/.fscd-qt
    substitute ${./fscd-launcher.sh} $out/bin/fscd \
      --subst-var-by shell ${runtimeShell} \
      --subst-var-by vars "${lib.concatStringsSep " " launcherVars}" \
      --subst-var-by target $out/bin/.fscd-qt
    chmod +x $out/bin/fscd
  '';
  disallowedReferences = [ qtEnv ];

  # whisper's CPU code for several kinds of processor; fscd picks one.
  postBuild = ''
    bash packaging/cpu-code/build.sh cpu-code
  '';

  postInstall = ''
    for lib in cpu-code/*.so; do
      [ ! -e "$lib" ] || install -Dm755 "$lib" -t $out/lib/fishsticks-and-custard/
    done
    install -Dm644 packaging/config.example.toml -t $out/share/fishsticks-and-custard/
    install -Dm644 packaging/hyprland/fsc.lua -t $out/share/fishsticks-and-custard/hyprland/
    install -Dm644 packaging/desktop/dev.fsc.FishsticksAndCustard.desktop -t $out/share/applications/
    install -Dm644 packaging/desktop/dev.fsc.FishsticksAndCustard.svg -t $out/share/icons/hicolor/scalable/apps/
    install -Dm644 README.md THIRD-PARTY.md -t $out/share/doc/fishsticks-and-custard/
  '';

  meta = {
    description = "Voice desktop assistant for Wayland desktops on Claude, Codex, Antigravity or OpenCode";
    homepage = "https://github.com/ManofJELLO/fishsticks-and-custard";
    license = lib.licenses.agpl3Only;
    mainProgram = "fsc";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
}
