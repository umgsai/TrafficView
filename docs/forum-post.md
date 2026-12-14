# TrafficView：零依赖、X11/Wayland 通吃的 Linux 网速常驻监控

> **一句话**：一个只读 `/proc`、sysfs 和 netlink 的守护进程，通过 D-Bus 广播采样；悬浮窗、托盘、命令行和 GTK4 设置界面都订阅同一份数据，不用各自去读系统文件。主程序纯 Rust，不依赖 GTK/Qt 运行时。

![悬浮窗与托盘](https://raw.githubusercontent.com/umgsai/TrafficView/master/docs/images/overlay.png)

当前版本 **v1.7.0**，提供 amd64 的 deb 包。本次为历史页新增「当日应用排行」，按天
列出各应用的上传、下载流量；功能默认关闭，数字是下限并单列未能归属的部分。
详见 [1.7.0 发行说明](releases/1.7.0.md)。

## 为什么又造一个轮子

Windows 下 TrafficMonitor 几乎是装机必备：桌面角落一行实时上下行，点开还能看 CPU、温度和历史流量。Linux 这边一直没有等价物：

- `nload`、`iftop`、`btop` 都是 TUI，看的时候得开个终端；
- conky 很强，但配置门槛劝退，而且绑定 X11；
- waybar / polybar 的自定义模块能用，但只服务于那一个面板；
- 各桌面面板 API 不统一，GNOME/Mutter 更是明确不支持 `wlr-layer-shell`。

于是干脆自己写一个：常驻悬浮窗 + 托盘 + 历史统计 + 告警，同时把数据以 D-Bus 和多种格式开放给别的面板消费。

## 现在能用的功能（v1.7.0）

### 悬浮窗

- 上下行速率、CPU、内存、GPU 使用率等显示项，CPU/GPU 温度可内联显示（`CPU 14%  70°C`）
- 可拖动、鼠标穿透、调透明度、置顶，位置跨重启恢复
- 皮肤用 TOML 描述：背景图 + 每项 rect 布局，支持阈值变色（warn / crit）
- 浅色壁纸下按背景自动加深文字，保证可读性
- 检测不到温度或 GPU 时，对应片段/整行自动隐藏，窗口高度随之收缩，不显示假数据

### 托盘

StatusNotifierItem + DBusMenu：暂停/恢复、显示/隐藏悬浮窗、切换网卡、打开设置界面或配置文件、退出。托盘和悬浮窗都用固定总线名做单实例保护，重复触发不会开出第二份。

### 设置界面

GTK4 + libadwaita 独立程序，七个页面：通用 / 网络 / 显示 / 告警 / 历史 / 插件与高级 / 关于。配置通过 D-Bus 整体提交，由守护进程校验后原子保存，改完即热加载，不用重启。

### 历史流量

SQLite 按分钟、日、月聚合。设置界面「历史」页有流量月历、今日/本周/本月汇总、按周和按网卡明细；月历把日期数字做成格子里的背景水印，每条日期格上方是上传、下方是下载，悬停可看当天的完整上下行数据。命令行也能查：

```bash
trafficview history today
trafficview history month --iface enp0s3
```

### 按应用统计（v1.7.0 新增，默认关闭）

想知道「今天微信用了多少、浏览器用了多少」，可以打开「历史 → 存储设置 → 按应用统计」。
选中某一天，历史页会列出各应用的上传、下载流量和占比；命令行用 `trafficview history apps`。

```bash
sudo systemctl enable --now trafficviewd-afpacket.service   # 启用随包提供的 helper
```

它依靠一个以 root 运行的小程序把数据包归属到进程（需要抓包权限和读取其他进程信息的权限），不开启就不会运行；
数据只存本机。要说明的是，**各应用的数字是下限**：走代理或 VPN 的流量会记到代理名下，
短暂运行的进程、系统服务的流量无法归属，这些会单列为「未能归属」。

### 告警

阈值 + 持续时间 + 冷却时间 + 静默时段，触发后走桌面通知。告警规则独立于渲染，托盘和悬浮窗可以同步变色。

### 多前端输出

`text`、`json`、`waybar`、`polybar`、`tmux` 五种格式，一行 JSON 直接塞进任何自定义面板：

```bash
trafficview status --format waybar
```

### 其他

- 中英文界面（`language = "auto" | "zh" | "en"`），覆盖托盘菜单、通知和设置界面
- 「关于」页手动检查 GitHub Releases 新版本，只检查与跳转，无后台检查、无遥测
- XDG 自启动、systemd user 单元、会话启动器一应俱全

## 架构：采集与展示分离

```
 /proc, sysfs, netlink
        │
        ▼
  只读守护进程 trafficviewd ─── D-Bus (com.trafficview.Daemon1)
        │                          │
        │                          ├── X11 / Wayland 悬浮窗
        │                          ├── StatusNotifierItem 托盘
        │                          ├── GTK4 设置界面
        │                          └── CLI / waybar / polybar
        │
        ▼
  SQLite 历史统计 + 阈值告警
```

这个拆分的直接收益是**所有前端读数永远一致**，不会出现托盘和面板各读各的 `/proc`、数字对不上的情况；前端全部无状态，挂了重开就行。

几条贯穿全项目的约束：

- 采集器只返回 `CollectorStatus { available, reason }`，不可用就说明原因，**不伪造零值**
- 采样差分统一用 `CLOCK_MONOTONIC`；首帧、计数器回退、`dt > 5s` 一律不产生速率，休眠唤醒不会出现尖峰
- 网速走 netlink `IFLA_STATS64`，一次 syscall 拿全部网卡，`/proc/net/dev` 只做兜底
- D-Bus 契约 v1 已冻结，新能力只加可选字段，旧客户端不受影响

## 桌面适配策略

Linux 没有统一的「任务栏 API」，所以按会话类型分三条路：

| 环境 | 悬浮窗方案 |
| --- | --- |
| X11（XFCE / Cinnamon / Mint 等） | `override-redirect` 顶层窗口，任意定位 |
| KDE Plasma / wlroots（Sway、Hyprland） | `wlr-layer-shell` |
| GNOME（Wayland） | 有 Xwayland 时自动改用 X11 后端，位置可持久化；没有才降级为普通窗口 |
| 任何面板 | `trafficview status --format waybar/polybar/tmux/json` |

GNOME 那条是踩过坑的结论：Mutter 既不支持 layer-shell，也不允许客户端设置坐标，硬扛没意义，不如在 Xwayland 存在时直接走 X11 后端。

## 性能（实测，VirtualBox 7 vCPU）

| 指标 | 预算 | 实测 |
| --- | --- | --- |
| daemon 稳态 CPU（1s 采样） | < 0.3% | 0.400%（未达标，继续优化中） |
| daemon RSS | — | 10.6 MB |
| daemon + 悬浮窗 | < 30 MB | 25.2 MB |
| `status` 延迟 p95 | < 80 ms | 54 ms |
| 启动到 D-Bus 名可用 | < 80 ms | 21–34 ms |

CPU 这一项差一点点达标，5s 采样对照是 0.133%，说明单次采样开销本身很小，主要花在唤醒和序列化上。不藏着，进度就写在这里。

## 安装

Debian / Ubuntu / Deepin：

```bash
sudo dpkg -i trafficview_1.7.0-1_amd64.deb
```

安装后登录时由 `/usr/libexec/trafficview-session` 拉起 daemon、托盘和悬浮窗（X11 与 Wayland 都会拉起）；也可以交给 systemd：

```bash
systemctl --user enable --now trafficviewd
```

源码构建：

```bash
git clone https://github.com/umgsai/TrafficView.git
cd TrafficView
cargo build --workspace --release
cargo build --manifest-path frontends/settings/Cargo.toml   # 设置界面
./packaging/build-deb.sh                                    # 可选：打 deb
```

## 实测覆盖与已知限制

**实机跑通过**：Deepin 25 / amd64、Linux Mint 22.3（Cinnamon / X11）、Ubuntu 26.04 LTS（GNOME 50.1 / Wayland，VirtualBox）。托盘菜单、悬浮窗拖动/穿透/皮肤热更新、设置界面读写、告警通知、无 GPU/无电池时的降级都验过。

**还没覆盖**：KDE Plasma（Wayland）、waybar 实际渲染效果、XFCE 下 24 小时长跑、GPU 真实硬件读数、eBPF 后端、网卡热插拔与休眠唤醒、rpm/AppImage 打包。

**已知限制**：

- 只有 Debian 包，rpm/AppImage 还没做
- 设置界面需要 GTK4 / libadwaita，Ubuntu 22.04 及更早版本装不上；后续计划把核心功能拆成不依赖 GTK 的独立包
- 按应用统计只统计当前活动网卡，数字是下限；AF_PACKET 抓包在高流量下的 CPU 开销还没有在真实网卡上实测。eBPF 后端仍是占位实现，选到会明确降级并给出原因
- Ubuntu 24.04 曾记录到运行异常，尚未复测

## 想听的意见

1. 你用的桌面环境 + 面板是什么？决定下一步优先补 KDE plasmoid 还是 waybar/GNOME 细节
2. 进程级流量对你重要吗？值不值得为此做独立的提权服务
3. 要不要做 TrafficMonitor 皮肤包转换器
4. 托盘图标现在是固定应用图标，你希望恢复成「图标内直接画实时速率」吗

项目地址：https://github.com/umgsai/TrafficView

欢迎 star、提 Issue、拍砖。技术方案在 `docs/linux-technical-plan.md`，当前进度与遗留项在 `docs/project-status.md`，发行说明在 `docs/releases/`，都随仓库公开。
