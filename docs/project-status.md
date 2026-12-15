# TrafficView 项目状态

> 最后更新：2026-12-15
> 当前里程碑：M0–M4 已完成（M2/M3 有少量真机项未覆盖），M5 进行中（Task 2 完成但性能预算未达标；Task 3 的 deb 部分完成，rpm/AppImage 未做）
> 当前版本：1.7.1（设置界面启用命令可选中复制与成功提示）

## 一句话

采集、D-Bus 守护进程、X11/Wayland 悬浮窗、托盘、GTK4 设置界面与历史/告警均已实现，
并在 Cinnamon/X11、Ubuntu 26.04 LTS（GNOME 50.1 / Wayland）实机跑通；版本已统一到
1.7.1，历史页可按天展示各应用的上传/下载排行（默认关闭，需启用随包提供的 AF_PACKET
helper；数字为下限并单列未归属部分；helper 未运行时的启用命令可选中、可复制并提示
复制成功），设置界面「历史」页提供流量月历与今日/本周/本月汇总，月历使用日期背景水印、
浅色格背景与上下行分色条形，星期标题恢复默认正文字号并提高对比度；「关于」页可检查 GitHub Releases 是否有新版本（只检查
与跳转），GUI 支持中英文，Debian 主包脚本与发行说明已就绪。剩余发布工程是 daemon
稳态 CPU 0.400% 未达 0.3% 预算、rpm/AppImage，以及完整文档与提交。

## 里程碑状态

| 里程碑 | 状态 | 说明 |
| --- | --- | --- |
| M0 采集 PoC | 完成 | `/proc` 采集、1024 进制格式化、单调时钟差分 |
| M1 X11 MVP | 完成 | 悬浮窗 + 托盘 + D-Bus v1 契约冻结；X11 与 GNOME/Wayland（Ubuntu 26.04）均已验证 |
| M2 显示与皮肤 | 代码完成 | Cinnamon/X11 15 项验收通过；GNOME/Wayland 显示、拖动与穿透降级通过；KDE/Wayland 与 waybar 未覆盖 |
| M3 历史/告警/网络 | 基本完成 | 两处真机项未验：网卡热插拔、重启/休眠/主题切换 |
| M4 高级指标 | 完成 | GPU/eBPF 无硬件实测；`process-ebpf` 为空占位 feature，`backend=ebpf` 恒降级 |
| M5 发布工程 | 进行中 | Task 2 完成（Step 4 未达标）；Task 3 完成 deb（rpm/AppImage 未做）；Task 4 完成 README/发行说明，专页文档未写；Task 1 未开始 |

## 1.7.1 发布物

- 版本：根 workspace 与 `frontends/settings` 均为 `1.7.1`
- 产物（执行 `./packaging/build-deb.sh` 后生成）：`dist/trafficview_1.7.1-1_amd64.deb`
  与 `dist/SHA256SUMS`
- 构建结果：release 构建、deb 打包与校验通过；包版本为 `1.7.1-1`，架构为
  `amd64`。最终包大小、依赖以 `dpkg-deb -I` 为准，SHA256 见 `dist/SHA256SUMS`。
- 1.7.1 相对 1.7.0：设置界面 helper 未运行时的启用命令拆为独立一行，改为等宽
  字体并支持鼠标选中，右侧新增「复制」按钮；复制后弹出「复制成功 / Copied to
  clipboard」提示。仅设置界面与文案变化，守护进程、D-Bus 契约、配置格式与历史库
  schema 不变。详见 `docs/releases/1.7.1.md`

## 1.7.0 发布物

- 版本：根 workspace 与 `frontends/settings` 均为 `1.7.0`
- 产物（执行 `./packaging/build-deb.sh` 后生成）：`dist/trafficview_1.7.0-1_amd64.deb`
  与 `dist/SHA256SUMS`
- 构建结果：release 构建、deb 打包与校验通过；包版本为 `1.7.0-1`，架构为
  `amd64`。最终包大小、依赖以 `dpkg-deb -I` 为准，SHA256 见 `dist/SHA256SUMS`。
- 打包方式：`packaging/build-deb.sh` + `dpkg-deb`，不依赖 debhelper/cargo-deb；
  依赖由 `dpkg-shlibdeps` 从暂存区二进制推导
- 包内容：`trafficview` / `trafficviewd` / `trafficview-settings` 三个程序、systemd
  user 单元、`/usr/libexec/trafficview-session` 会话入口、系统级自启动条目、两个桌面
  入口、hicolor 图标、README/dbus-v1/copyright/changelog；1.7.0 起另含 AF_PACKET
  特权 helper `trafficviewd-ebpf`、system 单元 `trafficviewd-afpacket.service` 与
  `com.trafficview.Ebpf1.conf`，安装后不自动启用
- 不包含：eBPF 后端的内核侧实现与 `trafficviewd-ebpf.service`；`backend=ebpf` 由
  daemon 按不可用降级
- 1.7.0 相对 1.6.0：历史页新增「当日应用排行」与「按应用统计」开关（默认关闭）；
  新增 D-Bus 方法 `GetAppUsage` 与命令 `trafficview history apps`；历史库 schema
  1 → 2（新增 `app_day` 表，老库自动升级）；deb 收录 AF_PACKET helper 但不自动启用。
  准确性边界与未实测项见 `docs/releases/1.7.0.md`
- 1.6.0 相对 1.5.2：第三行右侧新增已用/总内存（统一二进制单位），与 MEM
  同色对齐；右列累计左移约 12px（96 DPI）。已有 GPU 配置自动补充
  `mem_capacity` 项，显式关闭该项的配置保持关闭。
- 1.5.2 相对 1.5.1：修复托盘图标在 StatusNotifierWatcher 晚于托盘就绪（如
  登录时 Cinnamon 的 watcher 启动较慢）或 Cinnamon 重启更换 watcher 实例后
  永久消失的问题；改为按 watcher 的 D-Bus name owner 变化检测并重试注册，
  注册成功后刷新图标、提示与标题。
- 1.5.2 同时调整托盘提示文字格式：分隔符统一为 ` · `（原为两个空格或 `@`），
  温度传感器每行最多 3 个自动换行。涉及 `crates/tray` 与 `core::i18n` 的托盘文案，
  文案条数不变。提示的对齐方式由桌面环境决定，未改变。
  以上两项均不涉及守护进程行为、
  D-Bus 契约、配置格式与 SQLite schema 变更
- 1.5.1 相对 1.5.0：修复流量日历「周三」「周五」标题细横笔画显示不清晰；
  移除 caption 小字号，恢复随系统设置缩放的默认正文字号，并使用 0.85 不透明度
  的专用样式。仅设置界面变化，已有配置与历史数据无需迁移
- 1.5.0 相对 1.4.0：设置界面「历史」页月历视觉更新。日期数字改为格子中央的浅色
  背景水印，每个日期格增加浅色背景；日期格上方显示上传、下方显示下载，悬停整个
  格子统一显示日期、星期、上传与下载；无数据日期不再显示占位横线和空条；修复
  迷你条图例与实际颜色不符，上行改为浅蓝、下行保持深蓝；月份导航右箭头紧贴月份
  文字。仅设置界面变化，守护进程、D-Bus 契约、配置格式与 SQLite schema 不变
- 1.4.0 相对 1.3.0：设置界面「关于」页新增「软件更新」分组，手动检查 GitHub Releases，
  有新版本时打开发布页（只检查与跳转，不下载、不安装、不提权，无后台检查）；本地
  版本取自 dpkg，最新版本从资产文件名解析；区分网络不通、限流、HTTP 错误与响应无法
  识别；跟随系统代理环境变量。设置界面新增 ureq/serde_json/semver，守护进程、D-Bus
  契约与配置格式不变
- 1.3.0 相对 1.2.1：设置界面「历史」页重构为流量月历（逐日上下行、翻月、
  今日/本周/本月汇总卡、按周与按网卡明细）；D-Bus 新增只读
  `GetTrafficOverview` / `GetTrafficRange`，原 `GetTrafficSummary` 不变；
  历史页宽度随窗口自适应，修复选中卡片对比度、日历格撑宽与空数据灰条
- 1.2.1 相对 1.2.0：Wayland 会话自启动悬浮窗（`--session auto`）；GNOME 的
  `xdg_toplevel` 降级窗口支持左键交互式拖动；GNOME 存在 Xwayland 时改用 X11 后端，
  位置经 `overlay.position` 持久化并在重启后恢复；Wayland 悬浮窗增加
  `com.trafficview.Overlay` 单实例保护；修复托盘「显示/隐藏悬浮窗」因
  `OverlayVisible` 属性缓存而失效；悬浮窗基准宽度 232px、双列 4:3 分配、文字不再
  折行并在列尾裁剪；设置界面增加 `NoDisplay=true`，不再出现在应用列表
- 1.2.0 相对 1.1.1：GUI 中英文多语言（托盘、告警通知、设置界面 + `language`
  配置与 D-Bus 字段，125 条静态文案表）；修复部分发行版悬浮窗文字被
  cosmic-text 字重回退选中 Dingbats 符号字体导致的乱码；README 补充语言配置与
  卸载清理命令
- 1.1.1 相对 1.1.0：默认主题改 dark；设置界面新增「关于」页；CPU/GPU 温度默认
  内联显示；文档更正发行版支持范围
- 发行说明：`docs/releases/1.7.1.md`（1.7.0 / 1.6.0 / 1.5.1 / 1.5.0 / 1.4.x / 1.3.x / 1.2.x / 1.1.x / 1.0.x 见 `docs/releases/`）

启动链：登录时 `/etc/xdg/autostart/trafficview-session.desktop` 调用
`/usr/libexec/trafficview-session`，依次确保 daemon 在跑、等待 `com.trafficview.Daemon1`
可用、在 X11 与 Wayland 下拉起悬浮窗（Wayland 优先 layer-shell；GNOME 且存在
Xwayland 时改用 X11 后端以恢复窗口位置，无 Xwayland 才降级为 xdg_toplevel），
最后前台运行托盘。托盘与悬浮窗分别持有
`com.trafficview.Tray` / `com.trafficview.Overlay` 固定总线名做单实例保护。未使用 D-Bus
激活文件，避免测试环境被系统级激活的 daemon 干扰。

## 代码结构

| 路径 | 作用 |
| --- | --- |
| `crates/core` | 模型、配置、格式化、时钟 |
| `crates/collectors` | `/proc`、sysfs、netlink、eBPF/AF_PACKET helper |
| `crates/daemon` | D-Bus 服务 `com.trafficview.Daemon1`、历史 SQLite、告警、主题 |
| `crates/cli` | `trafficview` 命令行（status/history/config/skin/overlay/tray/settings/autostart） |
| `crates/tray` | StatusNotifierItem + DBusMenu（固定总线名单实例） |
| `crates/ui-x11` | X11 悬浮窗（tiny-skia 软件渲染，固定总线名单实例） |
| `crates/ui-wayland` | Wayland 悬浮窗（layer-shell；GNOME 降级为 xdg_toplevel，固定总线名单实例） |
| `crates/render` | 皮肤解析与离屏渲染 |
| `frontends/settings` | 独立 `[workspace]` 的 GTK4/libadwaita 设置界面（根 `Cargo.toml` 用 `exclude` 排除，根构建不解析 GTK） |
| `packaging/` | systemd 单元、会话启动器、桌面/自启动条目、图标、`build-deb.sh`、`build-release.sh` |
| `docs/` | D-Bus 契约、项目状态、发行说明、路线图 |

## 怎么跑

```bash
# 构建
cargo build --workspace --release                 # CLI + daemon
cargo build --manifest-path frontends/settings/Cargo.toml   # 设置界面（独立 workspace）

# 打包（quality gate + release 构建 + deb）
./packaging/build-deb.sh

# 源码运行（需同一会话总线，DISPLAY=:0）
./target/release/trafficviewd &
./target/release/trafficview overlay &
./target/release/trafficview tray &
./target/release/trafficview settings            # 或托盘右键 → Settings…
```

设置界面查找顺序：与 `trafficview` 同目录 → `PATH`。本地调试需要软链：
`ln -sf ../../frontends/settings/target/debug/trafficview-settings target/release/trafficview-settings`（`target/` 不入库，打包时两二进制同装 `/usr/bin`）。

## 最近验收（2026-12-15，1.7.1）

- 用户实机验收：停止 `trafficviewd-afpacket.service` 后进入设置界面「流量历史」页，
  启用命令可鼠标选中；点击「复制」后出现「复制成功」提示，剪贴板内容与命令一致；
  恢复 helper 后按应用统计恢复正常。
- 自动化：core i18n 7 项、设置界面 54 项测试通过，格式化与 Clippy（`-D warnings`）
  通过；`./packaging/build-deb.sh` 产出 `trafficview_1.7.1-1_amd64.deb` 并完成
  SHA256 校验。
- 本版仅设置界面与文案变化，未改动守护进程、D-Bus 契约、配置格式与历史库 schema。

## 最近验收（2026-12-13，1.7.0）

- 根 workspace 与设置界面独立 workspace 的格式检查、Clippy（`-D warnings`）
  和测试通过（根 257 项、设置界面 53 项）；`./packaging/build-deb.sh` 产出
  `trafficview_1.7.0-1_amd64.deb` 并完成 SHA256 校验。
- D-Bus 集成测试在隔离会话中通过：日期非法参数、开关切换状态、计数器回退、
  PID 复用、按网卡过滤、schema 1→2 升级与保留期清理均有覆盖。
- 实机（Deepin 25 / amd64）安装验收中定位并修复了三处问题：开关打开后轮询任务
  未重启、helper 缺少 `CAP_SYS_PTRACE`、以及缺少 `CAP_DAC_READ_SEARCH` 导致无法
  读取其他用户进程的 `/proc/<pid>/fd`；相关修正均已包含在 1.7.0 包内。
- 尚未实测：真实网卡上各应用之和与当日总量的偏差、AF_PACKET 高流量 CPU 开销、
  Deepin 上微信/QQ 桌面名称的自动匹配。应用排行数据以实机最终显示为准。

## 最近验收（2026-12-03，1.5.1）

- 根 workspace 与设置界面独立 workspace 的格式检查、Clippy（`-D warnings`）
  和测试通过；设置界面 50 项测试通过。
- `./packaging/build-deb.sh` 完成 release 构建、deb 打包与 SHA256 校验。
- 星期标题已改为默认正文字号，保留较高对比度；安装后「周三」「周五」的显示
  效果待用户实机确认，Linux Mint 与 Ubuntu 等其他环境本版未复测。

## 最近验收（2026-11-30，1.5.0）

- 历史页月历：日期数字背景水印、每个日期格浅色背景、上行在上/下行在下的顺序、
  无数据日期不显示占位横线与空条、右箭头紧贴月份文字，均经实际运行截图确认。
- 悬停整个日期格统一显示日期、星期、上传与下载；条形改为上行浅蓝、下行深蓝，
  图例同步修正为「深色为下行，浅色为上行」。
- `cargo fmt`、`clippy -D warnings`、`cargo test -p trafficview-core`（34 项）与设置
  界面独立 workspace（50 项）通过；`./packaging/build-deb.sh` 产出 1.5.0 包并校验。
- 未覆盖：Linux Mint 与 Ubuntu 26.04 上未运行；deb 安装验收待重装复核。

## 最近验收（2026-11-29，1.4.0）

- 检查更新（源码构建，Deepin 25 / amd64，已安装 1.2.0-1）：点击后显示
  「发现新版本 1.3.0，发布于 2026-11-29。」、发行说明与「前往下载」，
  经实际运行确认；指向不可达地址时显示「无法连接到 GitHub，请检查网络。」，
  英文文案同样经实际运行确认。
- 自动化：`update` 模块 24 项单元测试，覆盖文件名解析、响应解析、版本比较、
  假服务器下的成功 / 限流 / HTTP 错误 / 连接失败、dpkg 输出解析与中英文案。
- `cargo fmt`、`clippy -D warnings`、`cargo test --workspace` 与设置界面独立
  workspace（50 项）通过。
- 未覆盖：1.4.0 的 deb 尚未构建与安装验收；Linux Mint 与 Ubuntu 26.04 上未验证。

## 最近验收（2026-11-29，1.3.0）

- 设置界面「历史」页：月历逐日上下行、翻月、「今天」、今日/本周/本月汇总卡、
  按周与按网卡明细均已接入；`GetTrafficOverview` / `GetTrafficRange` 的 D-Bus
  契约测试覆盖非法 scope、非法日期与历史库不可用。
- 本周口径按周一至周日计算，单元测试覆盖跨月周、周日边界与闰年。
- 界面自适应：882 宽窗口下三列卡片数值完整；拉宽到 1500 时卡片等宽铺满、
  月历铺满宽度；窗口不再因页面最小宽度被撑大。
- `cargo fmt`、`clippy -D warnings`、`cargo test --workspace`（含设置界面
  独立 workspace，26 项）通过；`./packaging/build-deb.sh` 产出 1.3.0 包并校验。
- 未覆盖：GTK 界面的无障碍与多桌面环境实测；Ubuntu 24.04 运行异常仍未排查。

## 最近验收（2026-11-28，1.2.1 发布构建）

- 版本号：根 workspace 与 `frontends/settings` 均升至 `1.2.1`，两份 `Cargo.lock`
  同步更新。
- 质量门：`cargo fmt --all -- --check`、`clippy -D warnings`、`dbus-run-session --
  cargo test --workspace`，以及设置界面独立 workspace 的 fmt/clippy/test 全部通过。
- 发布链接：release 二进制用 Zig 0.15.2 以 `x86_64-linux-gnu.2.35` 为目标重新链接，
  三个二进制最高 `GLIBC_2.35`（`trafficviewd` / `trafficview-settings` 为 2.34）。
- 产物：`dist/trafficview_1.2.1-1_amd64.deb`（6,433,336 字节）与
  `dist/SHA256SUMS`；`dpkg-deb -I` 显示 Version `1.2.1-1`、Installed-Size 23476、
  Depends 为 `libadwaita-1-0 (>= 1.4~beta), libc6 (>= 2.35),
  libglib2.0-0t64 (>= 2.54.0), libgtk-4-1 (>= 4.0.0)`，`sha256sum -c` 通过。
- 文档：changelog、`docs/releases/1.2.1.md`、README、项目状态与 1.2.0/1.1.x
  发行说明的指引已同步。

## 最近验收（2026-11-27，1.2.0）

- 中英文多语言：`core::i18n` 173 条文案表、`language` 配置（`auto|zh|en`）与
  托盘菜单/tooltip、daemon 告警与桌面通知、设置界面「通用」页语言下拉全部接入；
  `fmt`、`clippy -D warnings`、`cargo test --workspace`（含设置界面独立 workspace）通过。
- 悬浮窗乱码定位：Linux Mint 22.3 / Cinnamon（GTK 4.14.5、libadwaita 1.5.0）上数字与
  字母被渲染成 ✚★✓。用独立 cosmic-text 0.12 用例对比确认：请求 `Weight::MEDIUM`(500)
  时字体回退只接受字重完全相等的字体，回退链落空后选中 `P052` / `D050000L`(Dingbats)；
  改用默认字重后恢复命中 `DejaVu Sans` / `Noto Sans` / `Noto Sans CJK SC`。
- 以项目 `trafficview-render` 直接渲染默认皮肤快照复核，文字恢复正常。
- 打包版本号取自 `cargo metadata`，将产出 `dist/trafficview_1.2.0-1_amd64.deb`；
  质量门与产物校验待执行 `./packaging/build-deb.sh`。

## 最近验收（2026-11-24，Deepin 25 / amd64）

- 1.0.0 Debian 主包构建通过：`dpkg-deb -I/-c`、conffiles、md5sums、依赖推导、
  `apt-get -s install` 模拟、临时 root 中 `dpkg --unpack` 均正常。
- 实机 `dpkg -i` 安装：启动菜单出现设置入口，daemon 可拉起，设置窗口正常工作。
- 打包过程中发现并修掉：启动菜单缺少主程序入口（补 `TrafficView` 桌面入口与会话启动器）、
  重复启动托盘/悬浮窗会产生第二份（补固定总线名）、D-Bus 激活文件干扰 daemon 集成测试
  （改为会话入口统一启动）。
- 同时修掉两处既有 clippy 报错（`ui-wayland` 的 `FrameSource` 大枚举、`ui-x11` 可合并的
  `match` 分支）。

## 最近验收（2026-11-25，1.0.2）

- 定位悬浮窗拖动不跟手：x11rb 将 `configure_window` 暂存在 16KB 发送缓冲，拖动期间只有
  下帧绘制才 flush；改为每批事件后主动 flush，拖动时轮询间隔 10ms→1ms。
- `draw` 在内容未变化的提前返回路径上也会 flush，位置预设和穿透切换不再等到下一帧。
- `fmt`、`clippy -D warnings`、`dbus-run-session -- cargo test --workspace` 通过；
  发行包 `dist/trafficview_1.0.2-1_amd64.deb` 构建成功。

## 最近验收（2026-11-24，1.0.1）

- 悬浮窗可读性：浅色背景下文字对比度不足，改为按背景色与整体透明度自动调整文字亮度，
  字号/字重/行高加大，并加 1px 内描边；`fmt`、`clippy -D warnings`、工作区测试通过。
- 托盘 `Network interface` 子菜单：定位到 `GetLayout` 忽略 `parent_id`，修复后子菜单
  返回 `Automatic` + 网卡单选项；补了布局单测。
- 托盘图标改为内嵌 64px 应用图标的静态图标，移除随速率重绘与 `NewIcon` 信号。
- `dist/trafficview_1.0.1-1_amd64.deb` 构建通过，`dpkg-deb -f` 校验版本与依赖正常；
  截图收录在 `docs/images/` 并写入 README 与 1.0.1 发行说明。

## 最近验收（2026-11-28，Ubuntu 26.04 / GNOME Wayland）

- 现象：Ubuntu GNOME/Wayland 登录后只有 daemon 与托盘，悬浮窗不出现；手工启动悬浮窗后
  左键拖动无效。原因分别是会话启动器只在 `XDG_SESSION_TYPE=x11` 时拉起 overlay，
  以及 `xdg_toplevel` 降级窗口没有处理指针事件。
- 修复：会话启动器在 X11/Wayland 下都拉起悬浮窗（`--session auto`）；Wayland 降级窗口
  绑定 `wl_seat`/`wl_pointer`，左键按下用 serial 调用 `xdg_toplevel.move` 交给合成器拖动；
  Wayland 悬浮窗补固定总线名单实例保护。
- 验证：重新构建的 1.2.0 包在 Ubuntu 26.04 LTS（GNOME 50.1 / Wayland，VirtualBox）上
  悬浮窗显示、左键拖动、会话自启动、托盘与设置界面均正常；新构建 overlay 连续渲染
  （4 秒 178 次 buffer attach）。GNOME 无 layer-shell，悬浮窗为普通窗口。
- 托盘「显示/隐藏悬浮窗」不生效：Wayland 前端未应用 `overlay.visible`，且读取
  `OverlayVisible` 的 zbus 代理默认 `Lazily` 缓存属性，首次读取后一直返回旧值。
  修复为关闭属性缓存、按采样周期复核，并只在可见性变化时处理一次。layer-shell
  未改动（销毁/重建，位置由锚点决定）；GNOME 的 `xdg_toplevel` 隐藏时保留窗口，
  提交全透明帧并清空输入区域，显示时恢复输入区域并重画，从而保持合成器给出的
  窗口位置。实测隐藏后 buffer attach 停止且无 `destroy`，显示后同一 `wl_surface`
  恢复渲染。
- 退出重开位置丢失：GNOME/Mutter 不允许 Wayland 客户端设置坐标，每次新建
  `xdg_toplevel` 都会被重新摆放。`--session auto` 在 GNOME 且 `DISPLAY` 可用时
  改用 X11 后端（Xwayland），位置经 `overlay.position` 持久化。实测位置
  300,200，退出并重开后仍为 300,200。

## 最近验收（2026-11-22，Cinnamon/X11）

- 桌面验收 15 项全过：托盘 6 项菜单、悬浮窗位置/透明度/穿透/皮肤热更新、设置窗口双向同步、断连降级与自动重连、开机自启文件写入。
- 过程中修掉 3 个真实缺陷（设置窗口保存必失败、空闲时感知不到 daemon 退出、无效皮肤路径杀死悬浮窗）。
- 托盘菜单点击无效的根因：Cinnamon 用 `EventGroup` 批量投递，托盘只实现了 `Event`。
- 退出残留悬浮窗的根因：daemon 退出后采样信号流不结束 + `try_recv` 把通道断开当成“暂时没帧”。

## 性能现状（M5 Task 2，`dist/` 产物，VirtualBox 7 vCPU）

| 指标 | 预算 | 实测 | 结论 |
| --- | --- | --- | --- |
| daemon 稳态 CPU（60s，1s 采样） | <0.3% | 0.400%（user 0.167 / sys 0.233） | **未达标** |
| daemon RSS | — | 10.6 MB | — |
| daemon + 悬浮窗 | <30 MB | 25.2 MB | 达标 |
| daemon + 悬浮窗 + 托盘 | <30 MB | 33.5 MB | 未达标 |
| `status` 延迟（30 次） | p95 <80ms | p95 54ms | 达标 |
| 皮肤预览（20 次） | p95 <150ms | p95 136ms | 达标 |
| 启动到 D-Bus 名可用 | <80ms | 21–34ms | 达标 |

基准（`cargo bench --workspace`）：格式化 0.75–0.95µs/6 值、单帧渲染 171µs、历史分钟查询 6.6µs / 日查询 5.4µs。

已做优化：0.617% → 0.400%（接口详情 netlink 事件驱动刷新 + 30s 兜底；历史库 `WAL + synchronous=NORMAL`）。5s 采样对照实测 0.133%，反推单样本约 0.7ms。

## 环境与磁盘

- 1.2.1 构建环境：Ubuntu 26.04.1 LTS / amd64，Rust 1.100.1；GTK 4.22.4、
  libadwaita 1.9.1（仅运行库，未装开发包，构建时用本地 pkg-config stub）。
  发布二进制用 Ubuntu 仓库的 Zig 0.15.2（clang/lld）以 `x86_64-linux-gnu.2.35`
  为目标链接，产物最高只要求 `GLIBC_2.35`；依赖由 `dpkg-shlibdeps` 推导，glib
  为 t64 命名。
- 当前开发/打包环境：Deepin 25（crimson）/ amd64 / X11；GTK 4.18.6、libadwaita 1.5.0；
  Rust 1.100.0。
- 1.5.0 的开发与验证环境：Deepin 25 / amd64；GTK 4.18.6、libadwaita 1.5.0；
  Rust 1.100.0（源码构建与 deb 打包）。
- 1.4.0 的开发与验证环境：Deepin 25 / amd64；GTK 4.18.6、libadwaita 1.5.0；
  Rust 1.100.0（源码构建，deb 待构建）。
- 1.3.0 的构建环境：Deepin 25 / amd64；GTK 4.18.6、libadwaita 1.5.0；
  Rust 1.100.0。
- 1.2.0 的构建与实机验证环境：Linux Mint 22.3（Cinnamon/X11）/ amd64；
  GTK 4.14.5、libadwaita 1.5.0；Rust 1.100.0。
- Wayland 验收环境：VirtualBox + Ubuntu 26.04 LTS（GNOME 50.1 / Wayland）/ amd64，
  单网卡 `enp0s3`、无 GPU；Rust 1.100.1。悬浮窗显示与拖动、会话自启动、托盘、
  设置界面均正常（GNOME 无 layer-shell，悬浮窗为普通窗口）。
- 桌面验收环境另有 VirtualBox + Cinnamon/X11（无 GPU、单网卡）；`perf` 不可用
  （paranoid=4），profiling 用 strace 与 5s 采样对照。
- 磁盘：根分区 62G，已用 28G（约 47%），可正常执行 release 构建与测试。

## 提交记录（近期）

```
4240635 fix(overlay): 修复 Wayland 下显隐失效与重启后位置丢失
5b56543 fix(overlay): 修复 Wayland 下悬浮窗不显示且无法拖动
82c54ba fix(packaging): 设置界面不在应用列表中显示
ffc4ae6 docs: 更新 README 悬浮窗截图为 4:3 双列布局
963b61e feat(render): 悬浮窗双列宽度比调整为 4:3
66cb2e8 fix(render): 加宽悬浮窗并禁止折行，避免两位数使用率时温度消失
b2f1b7e chore(release): 发布 1.2.0
```

1.2.1 的版本号、`Cargo.lock`、changelog、发行说明、README 与项目状态随发布提交，
并打 tag `v1.2.1`；1.3.0 与 1.4.0 的对应改动随各自的发布提交。

## 从这里继续

1. **完成 1.5.1 发布**：`./packaging/build-deb.sh` 产出 `dist/trafficview_1.5.1-1_amd64.deb`，
   安装后复核流量日历「周三」「周五」标题；推送 `master`，打 tag `v1.5.1`，上传 deb 与 `SHA256SUMS`
   到 GitHub Release。
2. **重装并复核最新包**：`sudo dpkg -i dist/trafficview_1.5.1-1_amd64.deb`，确认启动菜单
   同时有 `TrafficView` 与 `TrafficView Settings`、重复点击不产生第二份托盘/悬浮窗、
   托盘子菜单与静态图标正常、悬浮窗拖动跟手、注销重登后自启动正常；并验证
   `language` 在 auto/zh/en 下的托盘、通知与设置界面表现；随后复跑完整质量门。
3. **决定 CPU 预算方向**（阻塞 M5 Step 4）：继续优化慢变采集器/无订阅者跳过序列化，
   或在真实非虚拟化硬件复测后接受差距。
4. 继续 M5：Task 3 的 rpm/AppImage；Task 4 的 install/configuration/skins/plugins/
   desktop-support/permissions/release 专页；Task 1 的 TrafficMonitor 皮肤转换器。
5. **LICENSE 仍未提供**：打包测试可做，公开发布必须先由项目所有者决定许可证。

## 遗留清单（不阻塞发布）

- eBPF 内核侧（M4 Task 4 Step 3）：`process-ebpf` 为空 feature，`backend=ebpf` 恒返回不可用（已按规范降级并给原因）。
- M3 两处真机验收：网卡热插拔、重启/休眠/主题切换。
- M2 计划复选框未勾：仍缺 KDE/Wayland、XFCE 长跑与 waybar 覆盖（GNOME/Wayland 已覆盖）。
- M0–M2 三份计划的复选框仍为 0%，与代码实际交付不符，属记账欠账。
- 悬浮窗在 VirtualBox 软件渲染下会留旧像素残影（X 未重绘，非程序缺陷）。
- eBPF 内核侧仍未收录，`backend=ebpf` 恒降级；AF_PACKET helper 自 1.7.0 起随包提供，
  但默认不启用，需在设置界面按提示开启。

## 时序语义（长期约束）

- 所有采样差分用 `CLOCK_MONOTONIC`；首帧、计数器倒退、`dt > 5s` 不生成速率。
- `ts_ms` 为自单调时钟零点起的毫秒数，跨进程同基准。
