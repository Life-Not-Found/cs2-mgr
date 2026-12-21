#!/usr/bin/env bash
# Builds dist/cs2-mgr.exe (Windows x64) on Linux with Nix: rustup's windows-gnu target + the MinGW cross linker.
# The exe carries the UI and the in-game plugin; it needs no extra DLLs.
set -euo pipefail
cd "$(dirname "$0")/.."
PT=$(nix build --no-link --print-out-paths nixpkgs#pkgsCross.mingwW64.windows.pthreads)
nix shell nixpkgs#rustup nixpkgs#gcc nixpkgs#pkgsCross.mingwW64.buildPackages.gcc -c bash -c "
  rustup toolchain install stable --profile minimal -t x86_64-pc-windows-gnu >/dev/null
  CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
    RUSTFLAGS='-L $PT/lib --remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$PWD=/src' rustup run stable cargo build --release --target x86_64-pc-windows-gnu --target-dir target/windows -p cs2-manager
"
mkdir -p dist
cp target/windows/x86_64-pc-windows-gnu/release/cs2-manager.exe dist/cs2-mgr.exe
echo "dist/cs2-mgr.exe"
