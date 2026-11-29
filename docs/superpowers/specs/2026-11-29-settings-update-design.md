# 设置界面「检查更新」设计

> 日期：2026-11-29
> 状态：**切片 A 已确认**（2026-11-29，项目所有者决定「先做 A」）；切片 B 搁置，相关决策待做 B 时再定
> 目标版本：1.4.0（版本号与发行说明在收尾时处理）

## 0. 范围决定记录

| 决策点 | 结论 |
|---|---|
| 交付范围 | **首版只做切片 A**：检查 GitHub Releases + 「前往下载」打开 Release 页。不下载、不校验、不提权、不重启 |
| 提权方式 / 缺校验和策略 / 重启方式 | 搁置，属于切片 B |
| 发布脚本、补传 `SHA256SUMS`、标签规范 | 搁置，属于切片 B；切片 A 的版本号从资产文件名解析，不依赖标签前缀，也不需要校验和文件 |

切片 A 的实现约束（定稿）：

- 全部代码在 `frontends/settings`，新增 `update.rs`；`core::i18n` 增加中英文案；daemon 与 D-Bus 契约不变。
- 新增依赖只进设置界面 workspace：`ureq`（rustls + webpki-roots）、`serde`、`serde_json`、`semver`。
- 请求在**独立的短生命周期线程**执行，结果经 `async_channel` 回到 GTK 主线程；不得占用现有 D-Bus worker 线程，否则 10 秒超时期间会阻塞它的断连健康检查。
- 「前往下载」用 `gtk::LinkButton` 直指 Release 页面，与同页已有的 GitHub 链接同一写法。
- 本地版本：`dpkg-query` 读已安装包的上游版本；未通过 deb 安装或版本不是三段语义化版本时回退 `CARGO_PKG_VERSION`，不出现「无法比较」状态。
- 发布日期取 `published_at` 的 UTC 日历日，不随本机时区变化，保证文案可测。
- API 地址可被环境变量 `TRAFFICVIEW_UPDATE_API_URL` 覆盖，仅供测试指向本地假服务器，默认值为 GitHub。

## 1. 背景与现状

调研到的客观事实（2026-11-29）：

- 仓库 `github.com/umgsai/TrafficView`，公开，`master` 分支；没有 `.github/`，没有 CI，Release 为手工上传。
- 最新 Release 是 `v1.3.0`，资产只有 `trafficview_1.3.0-1_amd64.deb`（6.5 MB）。**所有 Release 都没有上传 `SHA256SUMS`**，尽管 `build-deb.sh` 在本地生成了它。
- 标签命名：`1.0.0`–`1.0.2` 无前缀，`v1.1.0` 起统一带 `v`。
- 代码里没有任何 HTTP/TLS 客户端依赖；设置界面目前完全离线，只与会话总线上的 daemon 通信。
- 用户当前通过 `sudo dpkg -i` 手动升级；发行说明里的升级步骤还要求手动 `pkill` 并重启会话入口。
- 本机已安装 1.2.0-1，可用于真实验收。
- `pkexec` / polkit 123 可用；`apt-get`、`dpkg-query`、`dpkg-deb` 均存在（deb 系发行版必备）。

## 2. 目标与非目标

**目标**

1. 在设置界面「关于」页一键检查 GitHub Releases 是否有新版本，并显示版本号、发布日期和发行说明摘要。
2. 有新版本时可一键完成下载、校验、安装，并引导重启程序。
3. 无网络、被限流、无匹配架构、用户取消授权等情况都有明确提示，不留半成品。

**非目标（首版不做）**

- APT 软件源、自动后台检查、托盘菜单入口、GPG 签名验证、rpm/AppImage 的更新。
- 不修改 daemon、D-Bus 契约和 `config.toml`：更新是用户主动的低频操作，不需要持久化任何设置。

## 3. 方案对比

| 方案 | 做法 | 优点 | 代价 | 结论 |
|---|---|---|---|---|
| A 只检查、跳转 | 调 Releases API，有新版给「前往下载」按钮 | 零权限、零风险、约 150 行 | 用户仍要开终端 `dpkg -i` | 作为第一个可独立合并的切片 |
| B 检查 + 一键安装 | A + 下载 deb、校验 SHA256、`pkexec` 提权 `apt install`、引导重启 | 真正的一键升级 | 需要提权链路、发布流程配合、更多错误路径 | **推荐**，与 A 同版本交付 |
| C 自建 APT 源 | GitHub Pages 托管 apt 仓库 + 签名密钥 | 最规范，`apt upgrade` 即可 | 密钥管理、仓库布局、发布流水线，工作量数倍 | 长期方向，不进本版 |

## 4. 推荐方案

### 4.1 代码放在哪里（A + B）

全部放在设置界面 `frontends/settings`，新增模块 `update.rs`；**daemon 不引入任何网络依赖**，保持它零网络、零 TLS 栈的常驻特性。HTTP 依赖只进已经依赖 GTK 的设置界面。

模块内部分两层，保证可测：

- **纯函数层（无 IO，单元测试覆盖）**：解析 Release JSON、从资产文件名提取版本、版本比较、架构匹配、SHA256 比对、限流识别、错误文案。
- **IO 层**：HTTP 请求、文件落盘、子进程（`dpkg-query`、`pkexec`、重启脚本），都通过一个很小的 trait 注入，测试时用本地假服务器和临时目录替代。

### 4.2 检查更新（切片 A）

- 请求 `GET https://api.github.com/repos/umgsai/TrafficView/releases/latest`，带 `Accept: application/vnd.github+json` 与 `User-Agent`，总超时 10 秒。该端点自动排除 prerelease 与 draft。
- 版本号**从资产文件名 `trafficview_<ver>-<rev>_<arch>.deb` 解析**，不依赖 tag 前缀（历史上前后不一致）；架构用 `dpkg --print-architecture` 匹配资产。
- 本地版本优先取 `dpkg-query -W -f='${Status}\t${Version}' trafficview` 中状态为 `install ok installed` 的上游版本，失败时（源码运行、未装包）回退 `CARGO_PKG_VERSION`。
- 比较用 `semver` crate：项目版本一直是三段数字；资产文件名解析不出三段版本的 Release 视为内容无法识别，不猜。
- 端点按创建时间而非版本号返回「最新」，所以客户端拿到后仍要比较；不比本地新就显示「已是最新版本」。
- 只在用户点击时联网，不做后台定时检查，不发送任何遥测。
- API base URL 支持环境变量覆盖（仅供测试指向本地假服务器），默认值硬编码为 GitHub。

### 4.3 HTTP 客户端选型（A）

| 选项 | 评价 |
|---|---|
| **ureq + rustls（webpki-roots）** | 采用。纯 Rust、同步 API 正好适配独立线程；deb 的 `Depends` 不会增加任何系统库；`ring` 需要的 C 编译器已在构建要求里 |
| 子进程调系统 `curl` | 零依赖，但 `curl` 并非所有发行版默认安装，错误只能解析 stderr，不采用 |
| reqwest | 异步、功能远超所需，编译更重，不采用 |

版本比较使用 `semver` crate（项目版本始终是三段数字，不自写比较逻辑）；Release JSON 用 `serde_json` 解析。

体积代价：设置界面二进制与 deb 预计各增加约 1 MB 量级，可接受。

### 4.4 下载、校验、安装（切片 B，搁置）

**下载**：流式写入 `$XDG_CACHE_HOME/trafficview/updates/<资产名>.part`，完成后改名；按 `Content-Length` 更新进度条，设 200 MB 上限防止异常响应撑爆磁盘。

**校验**：另下载同一 Release 的 `SHA256SUMS`，按文件名取期望值，与本地计算结果比对；不一致则删除文件并报错，绝不进入安装。Release 缺少 `SHA256SUMS` 时**严格拒绝安装**，退化为「前往下载」。

**提权**：`pkexec apt-get install -y <deb>` 的路线。用 `apt-get install` 而不是 `dpkg -i`，是为了让新增的依赖（例如未来引入的 GTK 版本）能自动从软件源解决。

为了不让提权入口变成「安装任意包」，不直接 `pkexec apt-get`，而是：

- 新增 polkit action `com.trafficview.install-update`（`auth_admin_keep`），带中英文说明，弹窗不再是裸的「apt-get」。
- 设置界面以 `pkexec /usr/bin/trafficview-settings --install-update <路径>` 重新调起自身，root 侧复用同一二进制，不新增第 4 个程序。校验逻辑因此是 Rust 代码，可单测。
- root 侧必须同时满足才安装：路径位于约定的缓存目录；文件名匹配 `trafficview_<版本>_<架构>.deb`；`dpkg-deb -f Package` 等于 `trafficview`；版本不低于已安装版本。通过后先复制到 root 私有临时目录再交给 `apt-get`，避免校验与安装之间被同用户进程替换文件。

**信任边界说明**：`SHA256SUMS` 与 deb 同源，防的是下载损坏与传输错误，防不了 GitHub 账号本身被盗。GPG 签名不在首版范围。

**重启**：安装成功后弹对话框「已更新到 X，重启程序后生效」，提供「立即重启」「稍后」两个选择，不做静默自动重启。「立即重启」由设置界面派生一个脱离会话的 `sh` 进程执行（因为它自己也会被结束）：结束设置界面、托盘、悬浮窗 → daemon 交由 systemd 时 `systemctl --user restart trafficviewd`，否则 `pkill -x trafficviewd` → `setsid /usr/libexec/trafficview-session`。这一串与 1.3.0 发行说明里写给用户的手动步骤一致。

### 4.5 界面

在「关于」页版本号下方新增「软件更新」分组：

- 状态行：「尚未检查」/「正在检查…」/「已是最新版本 1.4.0」/「发现新版本 1.5.0，发布于 …」/ 错误原因。
- 按钮：「检查更新」；有新版时出现「下载并安装」，缺校验和或源码运行时退化为「前往下载」（打开 Release 页面）。
- 有新版时显示发行说明正文（滚动区域，Markdown 不渲染，原样展示）。
- 下载阶段进度条；安装阶段显示「请在弹出的授权窗口中确认」并禁用按钮。
- 所有新增文案进 `core::i18n`，中英文各一份。

### 4.6 错误处理

切片 A 涉及的行：

| 场景 | 表现 |
|---|---|
| 离线 / DNS 失败 / 超时 | 「无法连接到 GitHub，请检查网络」 |
| API 限流（HTTP 403 且 `X-RateLimit-Remaining: 0`） | 「请求过于频繁，请稍后再试」，区分于普通 403 |
| Release 没有当前架构的 deb | 仍提示有新版本，附注「此版本没有适用于 <arch> 的安装包」 |
| 其它非 2xx 响应 / JSON 不含所需字段 | 「无法读取版本信息（HTTP <码>）」 |

以下属于切片 B：

| 场景 | 表现 |
|---|---|
| Release 缺 `SHA256SUMS` | 「此版本未提供校验和，无法自动安装」+ 前往下载 |
| 校验和不匹配 | 删除文件，「安装包校验失败，已丢弃，请重试」 |
| 用户在授权窗口点取消（pkexec 退出码 126） | 「已取消安装」，保留已下载文件供再次尝试 |
| root 侧校验或 `apt-get` 失败 | 展示退出码与 stderr 末尾若干行 |
| 非 deb 包安装（源码运行） | 不显示安装按钮 |

### 4.7 发布流程配套（切片 B，搁置）

1. `build-deb.sh`：`SHA256SUMS` 改为只写文件名（现在是 `dist/...` 路径），并随包上传。
2. 新增 `packaging/publish-release.sh`：基于 `gh release create` 上传 deb 与 `SHA256SUMS`，减少漏传。可选项，也可以继续手工上传。
3. 给现有 `v1.3.0` 手工补传 `SHA256SUMS`（本机 `dist/SHA256SUMS` 即为该包的校验和），否则带更新器的第一个版本无法通过它验证「真升级」。
4. 包内新增 polkit action 文件；`build-deb.sh` 暂存步骤相应增加。

## 5. 测试策略（TDD）

- **纯函数单测**：以脱敏后的真实 `v1.3.0` API 响应为夹具；覆盖 tag 有无 `v` 前缀、`1.10.0 > 1.9.0`、相等、三段以外格式、架构不匹配、缺校验和、校验和不匹配、限流响应、root 侧路径与包名校验。
- **不访问 GitHub 的集成测试**：本地 `TcpListener` 假服务器返回固定 JSON、deb 与校验和，走完检查 → 下载 → 校验；另给出错响应与截断下载。
- **不实际提权的安装测试**：root 侧校验函数对「合法包 / 包名不对 / 版本回退 / 路径越界」各一例。
- **手工验收**：本机 1.2.0-1 → 1.3.0 真实升级（前提是第 4.7 节第 3 条）；取消授权、拔网线、限流各走一遍；升级后确认托盘、悬浮窗、daemon 都是新版本。
- 质量门沿用 `build-deb.sh`：fmt、clippy `-D warnings`、两个 workspace 的测试。

## 6. 测试策略中属于切片 A 的部分

- 纯函数单测：以脱敏的真实 `v1.3.0` API 响应为夹具。
- 本地 `TcpListener` 假服务器的集成测试，不访问 GitHub。
- 不含下载、校验、提权、真升级相关用例。

## 7. 决策记录

- 2026-11-29：**首版只做切片 A**。下方问题 2–6 随切片 B 搁置，届时再定。

## 7. 风险

- **首个版本无法自测真升级**：更新器随 1.4.0 发布，但验证「真升级」需要一个更新的 Release。缓解：集成测试用本地假服务器；真实验收用本机 1.2.0-1 升 1.3.0（需补传校验和）。
- **polkit 弹窗体验因桌面而异**：Deepin / GNOME / Cinnamon 表现不同，需各看一次；无 polkit 的极简系统退化为「前往下载」。
- **License 缺失与公开发布**：与本功能无关，但 plasma 元数据里的 `MIT` 与仓库无 LICENSE 的矛盾仍在，建议一并处理。
