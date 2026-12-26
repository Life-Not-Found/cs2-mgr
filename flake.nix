{
  description = "CS2 Manager: playbook, game server install and in-game capture";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f system (import nixpkgs {
        inherit system;
        # steamcmd and steam-run are unfree. This only affects this flake's own package set.
        config.allowUnfree = true;
      }));
      # The manager's own window (cargo feature `window`): WebKitGTK, and GStreamer so lineup videos play in it.
      windowLibs = pkgs: with pkgs; [
        webkitgtk_4_1 gtk3 libsoup_3 glib-networking
        gst_all_1.gstreamer gst_all_1.gst-plugins-base gst_all_1.gst-plugins-good gst_all_1.gst-plugins-bad gst_all_1.gst-libav
      ];
    in
    {
      packages = forAll (system: pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "cs2-manager";
          version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [ "--package" "cs2-manager" "--features" "window" ];
          doCheck = false;
          nativeBuildInputs = [ pkgs.pkg-config pkgs.wrapGAppsHook3 pkgs.copyDesktopItems ];
          buildInputs = windowLibs pkgs;
          desktopItems = [
            (pkgs.makeDesktopItem {
              name = "cs2-manager";
              desktopName = "CS2//MGR";
              genericName = "CS2 Manager";
              comment = "Counter-Strike 2 playbook and practice server";
              exec = "cs2-manager --open";
              icon = "cs2-manager";
              categories = [ "Game" "Utility" ];
              keywords = [ "cs2" "manager" "counter-strike" "lineup" "server" ];
              startupNotify = true;
              actions.stop = { name = "Stop CS2//MGR"; exec = "cs2-manager --stop"; };
            })
          ];
          # On NixOS the CS2 server (game/cs2.sh) can only run inside steam-run. The manager uses steam-run automatically
          # when it is on PATH, so put it (and steamcmd) there for `nix run` too.
          postInstall = ''
            install -Dm644 crates/daemon/ui/icon.svg $out/share/icons/hicolor/scalable/apps/cs2-manager.svg
          '';
          preFixup = ''
            gappsWrapperArgs+=(--suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.steam-run pkgs.steamcmd pkgs.xdg-utils ]})
          '';
          meta.mainProgram = "cs2-manager";
        };
      });

      # NixOS: imports = [ cs2-mgr.nixosModules.default ]; programs.cs2-manager.enable = true;
      nixosModules.default = { config, lib, pkgs, ... }:
        let cfg = config.programs.cs2-manager; in {
          options.programs.cs2-manager = {
            enable = lib.mkEnableOption "CS2 Manager, with an entry in the application menu";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              defaultText = lib.literalExpression "the package of this flake";
              description = "The CS2 Manager package to install.";
            };
            openFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Open UDP port 27015, so other PCs can join the game server.";
            };
          };
          config = lib.mkIf cfg.enable {
            environment.systemPackages = [ cfg.package ];
            networking.firewall.allowedUDPPorts = lib.mkIf cfg.openFirewall [ 27015 ];
          };
        };

      apps = forAll (system: pkgs: {
        default = { type = "app"; program = "${self.packages.${system}.default}/bin/cs2-manager"; };
      });

      devShells = forAll (system: pkgs: {
        # nix develop
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo rustc rustfmt clippy rust-analyzer
            pkg-config
            python3          # tests/server/server_flow.py
            nodejs           # UI tests (jsdom)
            git curl jq
            steamcmd steam-run   # the manager runs the CS2 server through steam-run automatically on NixOS
          ];
          buildInputs = windowLibs pkgs;   # cargo run --features window -- --open
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          GIO_EXTRA_MODULES = "${pkgs.glib-networking}/lib/gio/modules";   # https in the window
          # GTK's file chooser ends the program when it cannot find its settings.
          XDG_DATA_DIRS = "${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}";
          shellHook = ''
            echo "CS2 Manager dev shell"
            echo "  cargo run                 start the manager on http://127.0.0.1:7878"
            echo "  cargo run --features window -- --open   the same in its own window"
            echo "  cargo build && python3 tests/server/server_flow.py target/debug/cs2-manager"
            echo "  steam-run and steamcmd are on PATH; the manager starts the CS2 server through steam-run automatically"
            echo "  nix develop .#plugin      adds the .NET SDK for plugin/CaptureThrows"
          '';
        };

        # nix develop .#plugin
        plugin = pkgs.mkShell {
          packages = with pkgs; [
            dotnetCorePackages.sdk_10_0  # CounterStrikeSharp 1.0.381 targets net10.0; keep <TargetFramework> in the csproj in step
            git
          ];
          DOTNET_CLI_TELEMETRY_OPTOUT = "1";
          shellHook = ''
            echo "Plugin shell: cd plugin/CaptureThrows && dotnet build -c Release"
          '';
        };
      });
    };
}
