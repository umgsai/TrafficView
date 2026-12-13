# 「每日应用流量排行」实施计划

> 日期：2026-12-13
> 设计：`docs/superpowers/specs/2026-12-13-app-usage-history-design.md`
> 分支：`feat/app-usage-history`
> 待定的 5 项按设计稿的推荐选项执行：helper 进 deb 但默认不启用；只做「选中某天」；
> 应用名 = 手动别名 → 桌面快捷方式 → 进程名；默认关闭；数字定位为下限并单列「未能归属」。

## 任务

1. **helper 三处改进**（`crates/daemon/src/netprobe.rs`、`bin/trafficviewd-ebpf.rs`）
   - 聚合器增加「进程 × 网卡」累计计数器，进程存活期间只增不减，PID 重用时清零。
   - 抓包改用 `recvfrom` 取得网卡序号，跳过回环网卡。
   - helper 读取可执行文件路径，新增 `GetProcessCounters()`；`GetProcesses` 行为不变。
2. **配置**（`crates/core/src/config.rs`、`daemon/src/dbus.rs`）
   - `history.app_usage`（默认 `false`）与 `[app_names]` 别名表。
3. **累计与存储**（`daemon/src/app_usage.rs`、`daemon/src/history.rs`）
   - 纯函数累计器：计数器回退、网卡过滤、按可执行文件名归并。
   - 历史库 schema 1 → 2，新增 `app_day` 表；老库自动升级。
4. **轮询接入**（`daemon/src/process_traffic.rs`、`daemon/src/service.rs`）
   - 开关开启时轮询 `GetProcessCounters`；调度器每帧把增量并入当日表，每 60 秒落盘。
5. **应用名**（`daemon/src/app_names.rs`）：别名 → `.desktop` → 进程名，带缓存。
6. **接口**：D-Bus `GetAppUsage(s ymd)`；命令行 `trafficview history apps [DATE]`。
7. **设置界面**：历史页「当日应用排行」分组、「按应用统计」开关、中英文案。
8. **打包与文档**：deb 收录 helper、系统服务与总线策略；README、changelog、`docs/dbus-v1.md`。

## 验收

- `cargo test` / `cargo clippy -D warnings` / `cargo fmt --check` 两个 workspace 全部通过。
- 开启开关并启动 helper 后，`trafficview history apps` 能输出当天排行。
