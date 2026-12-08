#!/usr/bin/env bash
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/../.." && pwd)
app_id=io.github.poyotoron.FrameUtils
binary="$repo_root/target/release/poyo-frame-utils"
output=
arch=$(uname -m)
runtime_branch=25.08
repo_dir=

while (($#)); do
  case "$1" in
    --binary|--output|--arch|--runtime-branch|--repo-dir)
      (($# >= 2)) || { echo "Missing value for $1" >&2; exit 2; }
      case "$1" in
        --binary) binary=$2 ;;
        --output) output=$2 ;;
        --arch) arch=$2 ;;
        --runtime-branch) runtime_branch=$2 ;;
        --repo-dir) repo_dir=$2 ;;
      esac
      shift 2
      ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

case "$arch" in
  aarch64|x86_64) ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 2 ;;
esac
if [[ -z "$output" ]]; then
  output="poyo-frame-utils-$arch.flatpak"
fi
[[ -f "$binary" ]] || { echo "Binary not found: $binary" >&2; exit 1; }
for command in flatpak install find mktemp; do
  command -v "$command" >/dev/null || { echo "Missing command: $command" >&2; exit 1; }
done

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
build_dir="$scratch/build"
if [[ -z "$repo_dir" ]]; then
  repo_dir="$scratch/repo"
fi

flatpak build-init --arch="$arch" "$build_dir" "$app_id" org.freedesktop.Sdk org.freedesktop.Platform "$runtime_branch"
install -Dm755 "$binary" "$build_dir/files/bin/poyo-frame-utils"
install -Dm644 "$script_dir/$app_id.desktop" "$build_dir/files/share/applications/$app_id.desktop"
install -Dm644 "$script_dir/$app_id.metainfo.xml" "$build_dir/files/share/metainfo/$app_id.metainfo.xml"
install -Dm644 "$repo_root/assets/icon.svg" "$build_dir/files/share/icons/hicolor/scalable/apps/$app_id.svg"
install -Dm644 "$repo_root/LICENSE" "$build_dir/files/share/licenses/$app_id/LICENSE"
install -Dm644 "$repo_root/THIRD_PARTY_NOTICES.md" "$build_dir/files/share/licenses/$app_id/THIRD_PARTY_NOTICES.md"

if find "$build_dir/files" -iname '*openvr_api*' -print -quit | grep -q .; then
  echo 'openvr_api must not be packaged inside /app' >&2
  exit 1
fi

flatpak build-finish "$build_dir" \
  --command=poyo-frame-utils \
  --share=ipc \
  --share=network \
  --socket=wayland \
  --socket=fallback-x11 \
  --device=dri \
  --device=shm \
  --talk-name=com.steampowered.SteamOSManager1 \
  --filesystem=xdg-config/openvr:rw \
  --filesystem=~/.local/share/Steam/config:rw \
  --filesystem=~/.local/share/Steam/logs:rw \
  --filesystem=~/.local/share/poyo-frame-utils:create \
  --filesystem=/opt/steamvr:ro \
  --filesystem=host-os:ro \
  --filesystem=/sys/class:ro
flatpak build-export --arch="$arch" "$repo_dir" "$build_dir" "$runtime_branch"
flatpak build-bundle --arch="$arch" "$repo_dir" "$output" "$app_id" "$runtime_branch"
