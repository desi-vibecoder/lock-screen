#!/usr/bin/env bash
set -euo pipefail

BIN_DIR="${HOME}/.local/bin"
CFG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/lock-screen"

echo "Building lock-screen (release)..."
cargo build --release

mkdir -p "${BIN_DIR}" "${CFG_DIR}"
install -m 755 "target/release/lock-screen" "${BIN_DIR}/lock-screen"

if [[ ! -f "${CFG_DIR}/config.toml" ]]; then
    install -m 600 "configs/config.toml" "${CFG_DIR}/config.toml"
    echo "Installed default config to ${CFG_DIR}/config.toml (mode 600)"
else
    echo "Existing config kept at ${CFG_DIR}/config.toml"
fi

echo
echo "Installed binary to ${BIN_DIR}/lock-screen"
echo "Make sure ${BIN_DIR} is in your PATH."
echo "Next: add the snippet from configs/niri-snippet.kdl to ~/.config/niri/config.kdl"
