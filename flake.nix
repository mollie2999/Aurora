{
  description = "Aurora — an unofficial native Steam desktop client written in Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
      cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      version = cargoToml.workspace.package.version;

      mkDeps = pkgs: {
        runtimeLibs = with pkgs; [
          cairo
          dbus
          glib
          gtk4
          libGL
          libadwaita
          libpulseaudio
          libx11
          libxcb
          libxcursor
          libxi
          libxkbcommon
          libxrandr
          openssl
          sdl3
          vulkan-loader
          wayland
        ];

        htmlHelperLibs = with pkgs; [
          glib
          gtk3
          webkitgtk_4_1
        ];

        buildInputs = with pkgs; [
          dbus
          glib
          libx11
          libxcb
          libxcursor
          libxi
          libxkbcommon
          libxrandr
          openssl
          wayland
        ];
      };

      mkAurora =
        pkgs:
        let
          inherit (pkgs) lib;
          inherit (mkDeps pkgs) runtimeLibs htmlHelperLibs buildInputs;

          nativeBuildInputs = with pkgs; [
            cmake
            makeWrapper
            ninja
            patchelf
            pkg-config
          ];
        in
        pkgs.rustPlatform.buildRustPackage {
          pname = "aurora";
          inherit version;
          src = lib.cleanSourceWith {
            src = ./.;
            filter =
              path: type:
              lib.cleanSourceFilter path type && !(type == "directory" && baseNameOf path == "target");
          };

          cargoLock.lockFile = ./Cargo.lock;

          cargoBuildFlags = [
            "-p"
            "aurora"
            "-p"
            "steamhost"
            "-p"
            "vk_overlay"
            "-p"
            "html_shim"
            "-p"
            "html_helper"
          ];

          # Mirror the Linux release workflow test set (.github/workflows/build.yml
          # and release.yml), excluding steamclient (Windows DLL) and crates
          # outside that release check.
          cargoTestFlags = [
            "-p"
            "i18n"
            "-p"
            "ui"
            "-p"
            "vdf"
            "-p"
            "model"
            "-p"
            "store"
            "-p"
            "vk_overlay"
            "-p"
            "html_shim"
            "-p"
            "html_helper"
          ];

          inherit nativeBuildInputs buildInputs;

          # Note: Windows steamclient64.dll / steamclient32.dll (used for Proton
          # games) are not cross-compiled by this flake, so Windows games
          # launched through Proton fall back to NoSteam.
          postInstall = ''
            release_dir="target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release"
            if [ ! -f "$release_dir/libVkLayer_aurora_overlay.so" ]; then
              release_dir="target/release"
            fi

            # Keep steamhost, aurora-html-helper, and the companion shared
            # libraries beside the aurora binary so current_exe().parent()
            # resolves them natively.
            install -d "$out/lib/aurora"
            mv "$out/bin/aurora" "$out/bin/steamhost" "$out/bin/aurora-html-helper" "$out/lib/aurora/"
            install -Dm755 "$release_dir/libVkLayer_aurora_overlay.so" "$out/lib/aurora/libVkLayer_aurora_overlay.so"
            install -Dm755 "$release_dir/libaurora_htmlsurface.so" "$out/lib/aurora/libaurora_htmlsurface.so"

            # Extend PATH for ffmpeg, fc-match (fontconfig), and xdg-open
            # (xdg-utils); runtime dlopen'd libraries are added via RPATH in
            # postFixup so LD_LIBRARY_PATH never leaks into games or Proton
            # processes launched by Aurora.
            makeWrapper "$out/lib/aurora/aurora" "$out/bin/aurora" \
              --prefix PATH : "${
                lib.makeBinPath [
                  pkgs.ffmpeg
                  pkgs.fontconfig
                  pkgs.xdg-utils
                ]
              }"

            install -d "$out/share/vulkan/implicit_layer.d"
            cat > "$out/share/vulkan/implicit_layer.d/VkLayer_aurora_overlay.json" <<EOF
            {
              "file_format_version": "1.1.2",
              "layer": {
                "name": "VK_LAYER_AURORA_overlay",
                "type": "GLOBAL",
                "library_path": "$out/lib/aurora/libVkLayer_aurora_overlay.so",
                "api_version": "1.3.0",
                "implementation_version": "1",
                "description": "Aurora in-game Vulkan overlay",
                "enable_environment": {
                  "AURORA_VK_OVERLAY": "1"
                },
                "disable_environment": {
                  "DISABLE_AURORA_OVERLAY": "1"
                }
              }
            }
            EOF

            install -Dm644 packaging/appimage/io.github.mollie2999.Aurora.desktop \
              "$out/share/applications/io.github.mollie2999.Aurora.desktop"
            install -Dm644 packaging/appimage/io.github.mollie2999.Aurora.appdata.xml \
              "$out/share/metainfo/io.github.mollie2999.Aurora.metainfo.xml"
            install -Dm644 assets/icon-256.png \
              "$out/share/icons/hicolor/256x256/apps/io.github.mollie2999.Aurora.png"
            install -Dm644 LICENSE "$out/share/licenses/aurora/LICENSE"
            install -Dm644 README.md "$out/share/doc/aurora/README.md"
          '';

          # Run after fixupPhase so shrink-rpath does not strip libraries that
          # are loaded via dlopen rather than listed in DT_NEEDED (GTK3/4,
          # Cairo, libadwaita, SDL3, Vulkan, Wayland/X11, WebKit2GTK). Using
          # RPATH avoids leaking LD_LIBRARY_PATH to child games and Proton
          # processes. Wrap aurora-html-helper after patching its RPATH so
          # WebKit2GTK can load glib-networking TLS/GIO modules for HTTPS.
          postFixup = ''
            patchelf --add-rpath "${lib.makeLibraryPath runtimeLibs}" "$out/lib/aurora/aurora"
            patchelf --add-rpath "${lib.makeLibraryPath htmlHelperLibs}" "$out/lib/aurora/aurora-html-helper"
            wrapProgram "$out/lib/aurora/aurora-html-helper" \
              --prefix GIO_EXTRA_MODULES : "${pkgs.glib-networking}/lib/gio/modules"
          '';

          meta = {
            description = "Unofficial native Steam desktop client written in Rust";
            homepage = "https://github.com/mollie2999/Aurora";
            license = lib.licenses.mit;
            mainProgram = "aurora";
            platforms = supportedSystems;
          };
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          aurora = mkAurora pkgs;
        in
        {
          default = aurora;
          inherit aurora;
        }
      );

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.aurora}/bin/aurora";
        };
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          deps = mkDeps pkgs;
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = with pkgs; [
              cargo
              clippy
              cmake
              ffmpeg
              fontconfig
              ninja
              pkg-config
              rust-analyzer
              rustc
              rustfmt
              xdg-utils
            ];

            inherit (deps) buildInputs;

            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (deps.runtimeLibs ++ deps.htmlHelperLibs);
            RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
          };
        }
      );
    };
}
