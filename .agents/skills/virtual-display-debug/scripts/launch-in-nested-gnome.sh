#!/usr/bin/env bash
set -euo pipefail

# 在轻量隔离（禁用用户扩展与动画）的嵌套 GNOME Shell 窗口中启动目标 GUI 程序。
# 仅隔离 GNOME Shell 自身的 dconf/XDG 配置，不篡改宿主桌面设置，也不隔离目标程序的真实用户数据目录。
#
# 用法:
#   NESTED_GEOMETRY=1520x940 ./launch-in-nested-gnome.sh [命令及参数...]
# 默认启动 /data/github/folio/target/debug/folio-desktop

GEOMETRY="${NESTED_GEOMETRY:-1520x940}"
ORIG_XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"

if [[ $# -eq 0 ]]; then
  APP_CMD=("/data/github/folio/target/debug/folio-desktop")
else
  APP_CMD=("$@")
fi

CFG_DIR="$(mktemp -d /tmp/folio-nested-gnome.XXXXXX)"
SHELL_LOG="$CFG_DIR/gnome-shell.log"
SHELL_PID=""
APP_PID=""

cleanup() {
  local exit_code=$?
  if [[ -n "$APP_PID" ]] && kill -0 "$APP_PID" 2>/dev/null; then
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  if [[ -n "$SHELL_PID" ]] && kill -0 "$SHELL_PID" 2>/dev/null; then
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
  fi
  rm -rf "$CFG_DIR"
  exit "$exit_code"
}
trap cleanup INT TERM EXIT

# 在独立 D-Bus 会话 + 临时 XDG_CONFIG_HOME 中禁用用户扩展与动画后启动嵌套 GNOME Shell
# 同时写入日志文件以便精确解析实际分配的 WAYLAND_DISPLAY（避免陈旧残留 socket 干扰）。
touch "$SHELL_LOG"
env XDG_CONFIG_HOME="$CFG_DIR" \
  XDG_CURRENT_DESKTOP=GNOME \
  GNOME_SHELL_SESSION_MODE=user \
  MUTTER_DEBUG_DUMMY_MODE_SPECS="$GEOMETRY" \
  dbus-run-session -- bash -c '
    set -euo pipefail
    gsettings set org.gnome.shell disable-user-extensions true || true
    gsettings set org.gnome.shell enabled-extensions "[]" || true
    gsettings set org.gnome.desktop.interface enable-animations false || true
    gsettings set org.gnome.desktop.interface color-scheme "prefer-dark" || true
    exec gnome-shell --nested --wayland
  ' > >(tee "$SHELL_LOG") 2>&1 &
SHELL_PID=$!

# 等待 Mutter 输出 "Using Wayland display name 'wayland-X'"（最多约 20 秒）
NEW_WAYLAND=""
for _ in $(seq 1 100); do
  if ! kill -0 "$SHELL_PID" 2>/dev/null; then
    echo "错误: 嵌套 GNOME Shell 启动后提前退出。" >&2
    exit 1
  fi
  if parsed="$(sed -n "s/.*Using Wayland display name '\(wayland-[0-9]\+\)'.*/\1/p" "$SHELL_LOG" | tail -n 1)" && [[ -n "$parsed" && -S "$RUNTIME_DIR/$parsed" ]]; then
    NEW_WAYLAND="$parsed"
    break
  fi
  sleep 0.2
done

if [[ -z "$NEW_WAYLAND" ]]; then
  echo "错误: 等待嵌套 GNOME Shell 输出 WAYLAND_DISPLAY 超时。" >&2
  exit 1
fi

echo "已检测到嵌套 GNOME Shell socket: WAYLAND_DISPLAY=$NEW_WAYLAND (尺寸 $GEOMETRY)"
# 留出少量时间等待 Mutter 完成初始化
sleep 1.2

# 启动目标 GUI 应用：强制连接到嵌套 WAYLAND_DISPLAY，同时恢复真实 XDG_CONFIG_HOME
env -u DISPLAY \
  WAYLAND_DISPLAY="$NEW_WAYLAND" \
  XDG_CONFIG_HOME="$ORIG_XDG_CONFIG_HOME" \
  "${APP_CMD[@]}" &
APP_PID=$!
echo "已在嵌套 GNOME Shell 中启动目标程序 (PID=$APP_PID): ${APP_CMD[*]}"

# 保持运行直到嵌套 GNOME Shell 窗口关闭
wait "$SHELL_PID"
