---
name: virtual-display-debug
description: >-
  在 Linux Wayland/GNOME 环境下启动隔离的虚拟屏幕或无扩展轻量嵌套 GNOME Shell 窗口来运行、观看和自动化截屏调试桌面 GUI 应用（如 Folio）。
  当需要避免抢占用户主桌面焦点/鼠标，或希望打开独立桌面窗口实时体验、用 xdotool + import 自动化点击/滚轮并截图验证界面时使用此技能。
---

# 虚拟屏幕与嵌套 GNOME Shell 调试指南

本技能沉淀了本机（GNOME Shell 46 + Wayland + XWayland + RTX 3060 Vulkan）实测跑通的三种隔离显示调试模式，按需求选用即可。

## 模式选型矩阵

| 模式 | 用户能否实时看到 | Agent 能否模拟点击/截屏 | 开销 | 适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **A. 无扩展轻量嵌套 GNOME Shell** | 能（完整独立桌面窗口） | 受限（Wayland 安全隔离默认拒绝跨客户端截屏与输入注入） | 低（已禁用扩展与动画） | **首选**：给用户直观展示与手动体验新版 GUI、验证真实 Wayland/Vulkan 行为 |
| **B. `Xephyr` 可见嵌套 X11 窗口** | 能（独立窗口实时旁观） | 能（`xdotool` + `import` 完整支持） | 低 | **首选自动化调试**：需要 Agent 模拟点击/滚轮并逐张截屏核验，同时不干扰主桌面鼠标焦点 |
| **C. `Xvfb` 纯无头虚拟屏** | 不能（纯后台） | 能（`xdotool` + `import` 完整支持） | 极低 | 后台静默回归验证或无需弹窗的 CI 截图检查 |

---

## 模式 A：轻量独立嵌套 GNOME Shell（无扩展，首选体验）

直接使用已封装好的启动脚本：[launch-in-nested-gnome.sh](./scripts/launch-in-nested-gnome.sh)。

```bash
# 默认打开 1520x940 轻量嵌套 GNOME Shell 并运行 folio-desktop
.agents/skills/virtual-display-debug/scripts/launch-in-nested-gnome.sh

# 自定义窗口尺寸与目标命令
NESTED_GEOMETRY=1600x960 \
  .agents/skills/virtual-display-debug/scripts/launch-in-nested-gnome.sh \
  /data/github/folio/target/debug/folio-desktop
```

脚本做了哪些关键隔离与减负：
1. **禁用扩展与动画（不影响宿主桌面）**：仅为 `gnome-shell` 进程创建临时 `XDG_CONFIG_HOME` 与独立 `dbus-run-session`，写入 `disable-user-extensions=true`、`enabled-extensions=[]`、`enable-animations=false`、`color-scheme='prefer-dark'`，避免加载 `tilingshell`、`DING` 等插件拖慢启动与占用内存。
2. **自动解析实际分配的 `WAYLAND_DISPLAY`**：从 Mutter 日志中解析 `Using Wayland display name 'wayland-X'` 并确认 socket 文件存在（避免强杀旧实例后残留的陈旧 `wayland-1` 文件导致误判）。
3. **保留目标程序的真实用户数据**：启动目标应用时显式 `env -u DISPLAY WAYLAND_DISPLAY="$NEW_WAYLAND" XDG_CONFIG_HOME="$ORIG_XDG_CONFIG_HOME"`，保证 `folio-desktop` 仍可读取用户的本地 SQLite 数据库、缓存与凭据。
4. **退出自动清理**：关闭嵌套 GNOME Shell 窗口后自动回收子进程与临时配置目录。

---

## 模式 B：`Xephyr` 独立可见 X11 窗口（Agent 自动化调试 + 实时旁观）

当需要用 `xdotool` 自动点击/滚轮并截图检查 UI 时使用此模式（所有虚拟鼠标事件只作用于 `:99` 内部，不抢占用户主桌面光标与焦点）：

```bash
# 1. 在宿主桌面弹出一个独立可见的测试屏窗口（需要用户看到）
DISPLAY=:1 Xephyr :99 -screen 1520x940 -title "Folio 独立测试屏 (:99)" -ac -nolisten tcp &

# 2. 启动目标程序进 :99（关键：必须 unset WAYLAND_DISPLAY！）
env -u WAYLAND_DISPLAY DISPLAY=:99 /data/github/folio/target/debug/folio-desktop &

# 3. 定位窗口并铺满测试屏
WID=$(DISPLAY=:99 xdotool search --onlyvisible --name "Folio" | head -n 1)
DISPLAY=:99 xdotool windowmove "$WID" 0 0
DISPLAY=:99 xdotool windowsize "$WID" 1520 940

# 4. 在 :99 内模拟点击、垂直滚轮并截屏
DISPLAY=:99 xdotool mousemove --window "$WID" 500 560 click 5
DISPLAY=:99 import -window "$WID" /tmp/shot.png
```

---

## 模式 C：`Xvfb` 纯无头虚拟屏（后台静默回归）

```bash
Xvfb :99 -screen 0 1600x960x24 -ac -nolisten tcp &
env -u WAYLAND_DISPLAY DISPLAY=:99 /data/github/folio/target/debug/folio-desktop &
```

其余 `xdotool` / `import` 操作与模式 B 完全一致。

---

## 实测避坑清单

1. **X11 嵌套模式必须 `env -u WAYLAND_DISPLAY`**：GPUI 等原生支持 Wayland 的框架只要检测到 `WAYLAND_DISPLAY`，就会忽略 `DISPLAY=:99` 直接把窗口弹回宿主桌面 `wayland-0`。
2. **嵌套 GNOME Shell 必须套 `dbus-run-session`**：否则会与宿主 GNOME 会话争抢 D-Bus 服务名；且 Wayland 安全模型下默认拒绝跨客户端 `org.gnome.Shell.Screenshot` 与 `xdotool` 注入，自动化点击截屏务必切到模式 B/C。
3. **只隔离 Shell 的配置目录，不隔离业务软件**：如果把临时 `XDG_CONFIG_HOME` 透传给 `folio-desktop`，会导致软件找不到本地配置和 SQLite 数据；务必在启动业务程序前恢复真实 `XDG_CONFIG_HOME`。
4. **验证是否真正关闭了扩展**：查看 `gnome-shell` 日志，确认不再出现 `tilingshell`、`Launching DING process` 等扩展初始化消息。
5. **精准结束进程，勿用 `pkill -f`**：`pkill -f "target/debug/folio-desktop"` 会把正在执行该命令的 bash 自身一并匹配杀掉；优先使用记录的 PID、`pkill -x folio-desktop` 或任务管理工具停止后台进程。
