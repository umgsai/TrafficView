# TrafficView：零依赖、X11/Wayland 通吃的 Linux 网速常驻监控

**TL;DR**：TrafficView 是一个开源的 Linux 系统监控小工具，目标是在 Linux 上复刻 TrafficMonitor 的体验——网速常驻显示、CPU/内存/温度、托盘图标里直接画速率、换肤、历史流量统计。纯 Rust 自绘，无 GTK/Qt 依赖，X11 与 Wayland 都覆盖。目前技术方案和六阶段开发计划已完成并开源，代码正在从采集模块起步，想先听听大家的意见。

## 为什么又造一个轮子

Windows 下 TrafficMonitor 几乎是装机必备：任务栏里一行 `↑1.2M ↓8.4M`，点开还有 CPU/温度/历史流量。Linux 这边一直没有一个等价的组合：

- `nload`、`iftop`、`btop` 是 TUI，看的时候要开一个终端；
- conky 很强，但配置门槛劝退，且依赖 X11；
- waybar/polybar 的自定义模块能用，但只服务于那一个面板；
- 各个桌面面板 API 不统一，GNOME 更是明确拒绝 `wlr-layer-shell`，硬套协议行不通。

所以打算正面解决这个问题，而不是再写一个 TUI。

## 它长什么样

- 托盘图标直接渲染动态速率数字（SNI，纯 Rust `ksni`，不落盘位图）
- X11 下 `override-redirect` 悬浮窗，想贴哪贴哪，支持鼠标穿透
- Wayland 下用 `layer-shell`（wlroots 系 / KDE Plasma 6 可用）
- GNOME 45+ 走自研 Shell 扩展，把数据放进顶栏
- waybar / polybar / tmux 通过 `trafficview status --format waybar` 拿单行 JSON
- 皮肤系统 `skin.toml`：背景图 + rect 布局表，语义和 TrafficMonitor 的 `skin.ini` 同构，后续提供转换器
- SQLite 记录日/月流量、阈值告警、多网卡自动选择（默认路由优先，自动跳过 docker/veth）

## 真正的技术差异：采集与展示分离

不像 Windows 版是单进程 MFC，TrafficView 把采集做成常驻守护进程 `trafficviewd`，通过 session D-Bus 每秒广播一份快照，托盘、悬浮窗、GNOME 扩展、waybar 模块都只是消费者：

```
tray / overlay / GNOME 扩展 / waybar / CLI
                  │  D-Bus (com.trafficview.Daemon1)
            trafficviewd  ←  /proc · netlink · hwmon · SQLite
```

好处是所有前端读数永远一致，不会出现"托盘显示 1M/s、面板显示 800K/s"的尴尬；也避免了每个人都去读 `/proc`。

其他几个刻意的选择：

- **纯 Rust 自绘**（tiny-skia + cosmic-text + x11rb/wayland-client），产物约 10MB 静态二进制，无运行时依赖；
- **网络走 netlink `IFLA_STATS64`**，一次 syscall 拿全部网卡，`/proc/net/dev` 只做兜底；
- **采样用 `CLOCK_MONOTONIC`**，休眠唤醒、计数器回绕都做跳变检测，不出尖峰；
- **插件是子进程 + 行分隔 JSON**，崩溃隔离，任何语言都能写；
- **进程级流量可选 eBPF**，默认关闭，没权限就明确降级，不伪造零值；
- 资源预算：CPU < 0.3%，RSS < 30MB，启动 < 80ms。

## 开发计划

| 阶段 | 内容 |
|---|---|
| M0 | 采集 PoC，与 nload/htop 对拍，误差 < 3% |
| M1 | daemon + D-Bus + X11 悬浮窗 + 托盘 + TOML 配置 |
| M2 | 皮肤系统、Wayland layer-shell、GNOME 扩展、waybar 输出 |
| M3 | 历史流量、告警、网卡策略、深浅色切换 |
| M4 | 磁盘/GPU/温度、插件宿主、可选 eBPF |
| M5 | deb/rpm/AppImage、皮肤转换器、发布文档 |

## 当前进度（说在前面）

**只有方案，还没有能跑的成品。** 目前仓库里是完整的技术调研、支持矩阵和 M0–M5 的分阶段开发计划，代码从 M0 采集模块开始写。发这个帖是想在动手前把方向校准一下。

## 想听的意见

1. GNOME 值不值得作为一等公民（要额外维护 Shell 扩展和 GJS）
2. 有没有必要兼容 TrafficMonitor 的皮肤包
3. 进程级流量对你有用吗，还是默认不做更清爽
4. 你用的桌面环境 + 面板是什么，方便的话留一下

项目地址：https://github.com/umgsai/TrafficView

欢迎 star、提 issue，或者直接在这里拍砖。设计文档都在 `docs/` 下，觉得哪里想得不周到，尽管说。
