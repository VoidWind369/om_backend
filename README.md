# om_backend

部落冲突国服联盟「登记」服务的 Rust 重构版。原项目为 Django（`E:\PycharmProjects\coc`），本仓库在保持旧前端协议完全可用的前提下，重写为异步 Rust 服务，并把数据库从 MySQL 迁移到 PostgreSQL。

- **业务核心**：登记（对战匹配）、积分、轮次、联盟状态判定、联络员/管理员、逆转券、QQ 机器人对接。
- **前端无关**：所有接口以 JWT + JSON 交互，旧小程序、QQ 机器人、未来的 Web 后台共用同一套 API；同时提供 `/api/v1` 前缀别名。
- **暂不迁移**：考试模块（`examine` 系列表与接口）；首页第三方页面抓取（`/`）。

## 技术栈

| 层 | 选型 |
| --- | --- |
| Web | axum 0.8 + tower-http |
| 运行时 | tokio |
| 数据库 | PostgreSQL 18 + sqlx 0.8（运行时查询 + 内嵌迁移） |
| 缓存 | 进程内 moka；配置 `REDIS_URL` 切 Redis（验证码跨实例共享） |
| 鉴权 | jsonwebtoken（HS256，兼容旧 token） |
| 外部依赖 | reqwest（联盟接口、微信 jscode2session） |

## 目录结构

```
src/
  main.rs              启动、迁移、CORS、优雅退出
  config.rs            环境变量配置
  error.rs             统一错误与旧响应包络
  models.rs            领域模型、枚举标签、时间工具
  db.rs                全部 SQL（数据访问层）
  auth.rs              JWT 签发/校验
  extract.rs           鉴权提取器、JSON/表单参数合并
  state.rs             连接池、HTTP 客户端、缓存
  service/
    alliance.rs        联盟状态判定（并行请求 + 本地库合并）
    matchmaking.rs     标签归一化与输赢判定（纯函数 + 单测）
    registry.rs        登记主流程（状态机）
    authz.rs           管理员权限校验
    view.rs            旧序列化结构复刻
  api/                 路由与处理函数，按业务域拆分
  bin/import_dump.rs   旧 MySQL 转储 -> PostgreSQL
  bin/issue_token.rs   联调用 token 签发
bot/                   QQ 机器人（独立 crate，同一工作空间）
  src/main.rs          事件循环、并发控制
  src/config.rs        环境变量配置
  src/backend.rs       om_backend 客户端（/bot/* 换身份 + 业务接口）
  src/qq/              QQ OpenAPI v2：网关、消息、图片上传
  src/command.rs       指令解析（含单测）
  src/handlers.rs      指令执行与排版
  src/reply.rs         回复类型与成功/错误排版
migrations/            建表 SQL（语义化命名）
web/                   Web 后台（原生 ES Modules + CSS，无构建）
  index.html           登录门 + 外壳 + 视图挂载点
  styles/              tokens / base / components / pages 四层
  scripts/             api、ui、session、main 与 views/*
scripts/               联盟接口模拟、冒烟测试
docs/                  接口文档、迁移手册
```

## 快速开始

```bash
# 1. 建库（示例）
createdb -h 127.0.0.1 -U postgres om

# 2. 配置
cp .env.example .env      # 按需修改数据库密码、联盟接口地址

# 3. 导入历史数据（内部会自动执行 migrations）
cargo run --bin import_dump -- --dump /path/to/coc.sql --truncate

# 4. 启动
cargo run --bin om_backend
```

默认监听 `0.0.0.0:8005`，与旧 gunicorn 端口一致，可直接替换反向代理上游。

`WEB_DIR` 指向的目录会被静态托管，所以启动后直接打开 `http://127.0.0.1:8005/` 就是 Web 后台，不需要另起前端 dev server。

### 本地无真实联盟接口时

```bash
python scripts/alliance_mock.py 18080 g
python scripts/alliance_mock.py 18081 bzlm
# .env 中把 ALLIANCE_G_URL / ALLIANCE_BZLM_URL 指到上述端口
```

### 冒烟测试

```bash
bash scripts/smoke.sh      # 需 psql 在 PATH 中，服务已启动
```

覆盖：鉴权、登记、幂等、冲突、积分修正、逆转、删除回滚、逆转券、公开接口。

## 配置项

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BIND` | `0.0.0.0:8005` | 监听地址 |
| `DATABASE_URL` | `postgres://postgres:369@127.0.0.1:5432/om` | 本地默认值 |
| `DB_MAX_CONNECTIONS` | `20` | 连接池上限 |
| `JWT_SECRET` | `md5("leinuococ")` 的十六进制 | **与旧环境保持一致**，否则旧 token 全部失效 |
| `SUPER_OPENID` | `hscoc` | 旧代码写死的特殊身份 |
| `WECHAT_APPID` / `WECHAT_SECRET` | 旧值 | 小程序登录 |
| `ALLIANCE_G_URL` / `ALLIANCE_G_CODE` | 旧地址 / `6` | G 盟标签查询 |
| `ALLIANCE_BZLM_URL` / `ALLIANCE_BZLM_CODE` | 旧地址 / `4` | 黑白不战标签查询 |
| `ALLIANCE_TIMEOUT_MS` | `3000` | 联盟接口超时 |
| `BIND_CODE_TTL_SECS` | `300` | QQ 绑定验证码有效期 |
| `REDIS_URL` | 空 | 配置后启用 Redis 缓存 |
| `CORS_ALLOW_ORIGIN` | `*` | 跨域来源 |
| `WEB_DIR` | `web` | 静态前端目录；不存在时只提供 API |
| `DEV_LOGIN` | `0` | `1` 时开启 `/dev/token/` 身份直登——**任何来源、任意身份都能换 token**。仅供测试，正式必须为 0 |
| `BOT_API_KEY` | 空 | QQ 机器人服务凭证。留空则 `/bot/*` 整体关闭 |
| `QQ_APP_ID` / `QQ_APP_SECRET` | 空 | QQ 开放平台机器人凭证（仅机器人进程读取） |
| `OM_API_BASE` | `http://127.0.0.1:8005` | 机器人访问后端用的地址 |

## QQ 机器人

旧机器人（`E:\PycharmProjects\qqbot\qqbot.py`，Python + `qq-botpy`）已迁移到同一工作空间的 `bot/` crate，并改成**只走 HTTP**：

- 不再直连 MySQL 查 `app_qq`，改为调 `GET /bot/session?qq=` 由后端把 QQ openid 翻译成身份；
- 不再直连 Redis 存考试状态（该模块数据本就没迁移，指令会明确回「暂不可用」）；
- 不再自己用写死的密钥签 JWT，改为后端签发短期 token，权限判定与小程序完全一致。

> 机器人进程里既没有数据库口令，也没有 `JWT_SECRET`。即使机器人机器被攻破，攻击面也只是「能调机器人接口」，而不是「能伪造任意用户身份」。

```bash
cargo build --workspace          # 服务端 + 机器人一起构建
cargo run -p om_qqbot            # 启动机器人（从仓库根目录读 .env）
cargo test -p om_qqbot           # 指令解析单测
```

工作原理、全部指令与新老接口对照见 [`docs/BOT.md`](docs/BOT.md)。

## Web 后台

`web/` 是官方自带的管理界面，由 Rust 进程直接托管，零构建、零依赖：原生 ES Modules + 原生 CSS，改完刷新即生效，`cargo build` 不需要重新跑前端产物。

### 页面

| 路由 | 页面 | 内容 |
| --- | --- | --- |
| `#/desk` | 指挥台 | 当前轮次、倒计时、我方登记进度、我的部落、本轮登记、最近积分修正 |
| `#/register` | 登记 | 三段式：选我方部落 → 填对手标签（自动查状态出简报）→ 落子，带判决条 |
| `#/records` | 对战记录 | 本轮全站 / 部落历史两个视角，状态筛选、搜索、就地逆转与删除 |
| `#/clans` | 部落档案 | 全量部落检索排序，抽屉里看联络员与维护动作 |
| `#/ops` | 运营后台 | 轮次指挥、管理员权限、积分修正、逆转券四个 tab |

### 几条刻意的取舍

- **无框架、无构建**：这类后台的交互复杂度不需要框架，省掉工具链就没有升级和构建失败的风险。状态放在模块作用域，视图函数返回 HTML 字符串，`mountLayer` 负责挂载与清理。
- **单强调色**：全站只有一个琥珀橙 `--accent`，只留给当前页面的主操作与选中态；危险动作走 `--lose` 红，其余一律中性面板色。权限片、状态片用语义色的浅版，避免整屏发光。
- **等宽数字**：分数、标签、时间戳统一 `tabular-nums`，列与列之间对齐，扫读不会跳。
- **权限前置隐藏**：导航项、运营后台的 tab、页面里的按钮都按 `can(PERM.*)` 决定是否渲染，而不是渲染后禁用——看不见不该点的东西。直接改地址栏进越权页面会被挡回指挥台。后端仍然独立校验，前端隐藏只是减噪。
- **手机优先**：窄屏下表格改成卡片列表（记录页是「标签: 值」两列，部落页是两行紧凑卡），不再横向滑动；底部标签栏避让 iPhone 手势条；输入框锁 16px 避免 iOS 聚焦时整页缩放；触控区不小于 44px。
- **触控与键盘**：`:focus-visible` 2px 描边，`prefers-reduced-motion` 下全部动效降到 0.001ms。
- **登录态**：token 存 `localStorage`，401 自动清空并回到登录门。浏览器端目前走 `/dev/token/` 的身份直登（填身份号即进入），等微信网页授权接入后替换。

### 改前端时注意

- 设计令牌集中在 `styles/tokens.css`，改配色/间距/字号只动这一个文件。
- 所有后端数据进 DOM 前必须过 `ui.js` 的 `esc()`，包括数字字段（后端存在字符串型数字）。
- 时间字段没有时区，`ui.js` 的 `parseCnTime()` 显式按 `+08:00` 解析，不要直接 `new Date(str)`。
- 新增页面：在 `views/` 加文件，然后在 `main.js` 的 `ROUTES` / `TITLES` 里注册，轨道导航按 `index.html` 的 `.rail__item` 增加序号项；需要权限的页面在 `session.js` 的 `ROUTE_PERMS` 里声明所需权限。

## 局域网与手机访问

大部分用户在手机上用，所以服务默认监听 `0.0.0.0:8005`。要让别的设备连进来，还差一道 Windows 防火墙。

### 1. 放行端口（需要管理员，本仓库脚本已备好）

双击 `scripts\allow_firewall.cmd`，在 UAC 弹窗里点「是」。等价命令：

```powershell
New-NetFirewallRule -DisplayName "om_backend 8005" -Direction Inbound -Action Allow `
  -Protocol TCP -LocalPort 8005 -Profile Any
```

脚本只开 TCP 8005 一个端口。如果这台机器经常连外面的 WiFi，建议把常用网络改成「专用网络」并把 `-Profile` 改成 `Private, Domain`，公用环境下就不放行。

### 2. 手机打开

先在 `ipconfig` 里找到本机局域网地址（形如 `192.168.31.86`），手机连同一个 WiFi 后访问：

```
http://192.168.31.86:8005/
```

登录时填**身份号或部落标签**，直接进入（测试阶段没有口令，见下一节）。

连不上时按顺序排查：

1. `Test-NetConnection <本机IP> -Port 8005` 在另一台电脑上是否通 → 不通是防火墙没放行；
2. 手机与电脑是否同一个网段（NAT / 访客网络会隔开）；
3. 路由器是否开启「AP 隔离」，开了的话同网段设备之间也互访不了；
4. 电脑休眠 / 防火墙第三方安全软件（360、火绒）会另起一套规则。

### 3. 登录：测试阶段先直登，OAuth 上线后替换

正式方案是微信网页授权（OAuth）：用户在微信里打开，静默拿到 openid，不用输任何东西。这需要**已认证服务号 + 备案域名 + 公众号后台配置回调**，短期内上不了。

所以测试阶段用 `DEV_LOGIN=1` 开一条直登通道：填身份号（账号 ID）或 `#部落标签`，服务端核对存在性后直接签发 token。

**这条通道没有鉴权。** 凡是能访问到 `http://<内网IP>:8005/` 的人，都能冒充任意身份——包括管理员。因此：

- 只在内网/测试期开；不要把地址发到联盟群外面；
- 每次直登都会在日志里留一行 `身份直登 ip=… account=…`，出问题能查到谁从哪来；
- OAuth 接上后把 `DEV_LOGIN` 改回 `0`，这条通道立刻关闭（前端会提示「服务端未开启身份直登」）；
- 若测试期间发现有人乱来，除了关开关，还可以换 `JWT_SECRET` 让所有已签发 token 立即失效。

## 数据库结构变更

旧表名承载了错误语义（`app_user` 存的是部落、`app_openid` 存的是用户），新结构已纠正：

| 旧表 | 新表 | 说明 |
| --- | --- | --- |
| `app_user` | `clans` | 部落档案（主键仍是标签） |
| `app_openid` | `accounts` | 微信登录身份 |
| `app_openid_user` | `clan_contacts` | 身份 ↔ 部落 联络员关系 |
| `app_record` | `battle_records` | 对战登记，双方各一条镜像记录 |
| `app_time` | `rounds` | 轮次 |
| `app_scorechange` | `score_adjustments` | 单条记录的积分修正 |
| `app_admin` | `admins` | 管理员 |
| `app_adminpower` | `permissions` | 权限字典（code 语义化） |
| `app_admin_admin_power` | `admin_permissions` | 管理员 ↔ 权限 |
| `app_adminlog` | `admin_logs` | 操作日志（`identification` → `subject`） |
| `app_surewin` | `comeback_tickets` | 逆转券 |
| `app_qq` | `qq_bindings` | QQ ↔ 身份 |
| `app_timelook` | `round_views` | 轮次查看日志 |
| `app_apknum` | `app_releases` | APK 版本 |
| `app_userlevel` | `clan_levels` | 部落等级（暂未开放接口） |

字段级改名（举例）：

| 旧字段 | 新字段 | 原因 |
| --- | --- | --- |
| `unionchoices` | `alliance` | 后缀 `choices` 是 Django 实现细节 |
| `statechoices` / `resultchoices` / `methodchoices` | `status` / `result` / `method` | 同上 |
| `historical_score` | `score_before` | 明确「该轮登记前的积分」 |
| `opponent_clan_id` | `opponent_tag` | 指向的是部落标签，不是自增 ID |
| `time_id` | `round_id` | 明确指向轮次 |
| `lock` | `is_open` | 取反后语义更正（`lock=false` → `is_open=true`） |
| `judge` | `judge_high_wins` | 说明为「标签大者胜」 |
| `time_jin` | `published_at` | 明确为 50 时间发布时间 |

枚举数值全部保持不变，历史数据与旧前端无需转换。

## 与旧实现的行为差异

迁移以「旧前端不改代码即可用」为第一原则，仅在旧实现存在缺陷或安全问题时做最小修正，均已在此列明：

1. **修复标签被写坏**：旧 `tag_result()` 把 `0` 替换成 `O` 后回写到 `validated_data['tag']`，导致入库标签含 `O`。新实现只在比较副本上替换。
2. **删除登记给出明确提示**：旧库 `scorechange` 对记录是 `PROTECT`，删除有积分修正的记录会 500；新实现返回「该轮存在积分修正，请先撤销积分修正后再删除」，避免账目漂移。
3. **`POST /init/mysql/` 需要登录**：旧实现整个视图免鉴权，任意人可触发积分重算，属数据完整性风险。
4. **登记返回真实记录 ID**：旧实现把返回体 `id` 硬编码为 `1`。
5. **`/user/` 查不到部落时返回业务错误**：旧实现在带 `statechoices` 参数时会 500。
6. **首页 `/`**：旧实现抓取第三方站点生成图片墙，与业务无关，本次不迁移；`/health` 提供健康检查。
7. **考试模块**：接口与表均未迁移（按需求）。

## 测试

```bash
cargo test          # 标签归一化、输赢判定等纯逻辑单测
bash scripts/smoke.sh
```

## 后续

- 考试模块如需回归，可按现有分层补 `questions` / `answers` / `exam_records`。
- Web 后台可继续补：Q 群/微信侧的运营视图、轮次历史对比、部落改名留痕。

## 环境变量与安全

`.env.example` 里 `DEV_LOGIN=0` 是默认值，部署时不要改成 1。开发态登录不做任何凭据校验，只要能访问 `/dev/token/` 就能拿到任意身份（含超管）的 token。
