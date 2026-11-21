# QQ 机器人

旧机器人在 `E:\PycharmProjects\qqbot`（`qqbot.py`，Python + `qq-botpy`，558 行单文件）。本目录下的 `bot/` 是它的 Rust 重写版，与后端同属一个 Cargo 工作空间。

## 一、为什么要重写，而不是直接改

旧实现有三处架构问题，靠改配置解决不了：

| 问题 | 旧做法 | 后果 |
| --- | --- | --- |
| 直连数据库 | `select_qq()` 用 `pymysql` 连 MySQL，`select app_qq inner join app_openid` | 机器人进程持有生产库账号；表结构一改就静默挂掉；绕过所有业务校验 |
| 直连缓存 | 考试状态用 `redis.Redis(...)` 直接读写 | 状态散落在两个进程，重启/迁移即丢；无法审计 |
| 自己签 token | `jwt.encode({openid, time}, md5("leinuococ"))` | 密钥硬编码在客户端；拿到这个脚本就能伪造任意用户身份调后端 |

重写后只有一条规则：**机器人只通过 HTTP 调 om_backend，不碰任何存储。**

## 二、鉴权模型

```
QQ 用户
  │  群 @ / 单聊
  ▼
om_qqbot ──(x-bot-key: BOT_API_KEY)──▶ GET /bot/session?qq=<openid>
                                          │  后端查 qq_bindings；无则按 AUTO_CREATE_ACCOUNT 决定自动建号或返回提示
                                          ▼
                                    { created, account_id, token }
  │
  └──(token: <用户 token>)──▶ /record、/user、/sure/win ……（与 Web 端同一套接口、同一套权限校验）
```

- **服务凭证 `BOT_API_KEY`** 只证明「这是受信任的机器人进程」，不绑定任何用户；
- **用户 token** 由后端按 `accounts.openid` 签发，有效期 1 小时；
- 机器人进程**不持有** `JWT_SECRET`，也不持有数据库口令。

> `qq` 参数实际是 QQ 侧的 **openid**：群聊里是 `member_openid`，单聊里是 `user_openid`。二者不同，因此同一人在不同会话里会被当成不同账号——这是 QQ 的 openid 机制决定的，旧版同样如此。若需要跨群/跨会话同一身份，后续可在 `qq_bindings` 上做人工映射。

### 身份模型：QQ 即身份，无需绑定

系统没有微信小程序这条渠道。QQ 开放平台给出的 openid 直接作为账号身份。是否「首次见到就自动建账号」由 `AUTO_CREATE_ACCOUNT` 控制（**默认关闭**）：关闭时未注册的 QQ 会收到注册提示、需由管理员先建号；开启时后端以该 openid 新建账号并写入 `qq_bindings`，之后每次都复用。**不再有「绑定 / 解绑」动作，也不需要验证码。**

## 三、模块职责

| 文件 | 职责 |
| --- | --- |
| `src/main.rs` | 启动、事件循环、并发信号量、回复发送（按消息独立计数 `msg_seq`，超出被动回复上限的部分改走主动消息） |
| `src/config.rs` | 环境变量 |
| `src/backend.rs` | om_backend 客户端：`/bot/*` 换身份 + 业务接口，统一包络解析 |
| `src/qq/mod.rs` | `Chat`（群/单聊）、`IncomingMessage` |
| `src/qq/api.rs` | OpenAPI v2：access_token 缓存、发文本、发图片（URL 或本地文件 base64），被动/主动两种模式 |
| `src/qq/gateway.rs` | WebSocket：取地址 → HELLO → IDENTIFY → 心跳 → 事件分发，断线指数退避 |
| `src/command.rs` | 指令解析（显式枚举 + 单测）与文字菜单；`parse_all` 负责把一条消息里的多条指令切开 |
| `src/handlers.rs` | 指令执行：调接口、排版回复；逐条解析、逐条执行、逐条回复 |
| `src/reply.rs` | 回复类型、正文文字链（`cmd_link`）、JSON 容错取值 |

## 四、指令与新老接口对照

机器人侧全部改为 `/bot/*` + 新后端接口，旧 Django 路径不再使用。

| 指令 | 旧调用 | 现在 | 鉴权 |
| --- | --- | --- | --- |
| `部落对战#我方#对手` | `POST record/` | `POST /record` | 用户 token |
| `查询部落#标签` | `GET user/?tag=`（无 token） | `GET /bot/clan?tag=` | 服务凭证 |
| `查询日记#标签#页码` | 拼 `119.91.53.206:20021` 图片地址 | 拼 `BOT_DIARY_IMAGE` 模板 | 无 |
| `我的身份` / `我的部落`（可带 `#页码`） | `GET qq/one/?qq=` | `GET /qq/one?qq=` | 用户 token |
| `查询身份#身份号`（可带 `#页码`） | — | `GET /qq/one?id=` | 用户 token |
| `查权限编号` | `GET user/admin/power/` | `GET /user/admin/power` | 用户 token |
| `添加部落#` / `添加虫子#` | `PUT user/` | `PUT /user` | 用户 token |
| `重新登记#` | `POST record/delete/` | `POST /record/delete` | 用户 token |
| `部落状态#标签#状态` | `POST user/update/state/` | `POST /user/update/state` | 用户 token |
| `部落名字#标签#名字` | `POST user/update/name/` | `POST /user/update/name` | 用户 token |
| `修改积分#标签#偏移#分数` | `POST score/change/` | `POST /score/change` | 用户 token |
| `部落开战` | `GET time/lock/` | `GET /time/lock` | 用户 token |
| `发布时间#` / `发布40时间#` | `POST time/`、`POST time/jin/` | `POST /time`、`POST /time/jin` | 用户 token |
| `更新积分#标签` | `POST init/mysql/` | `POST /init/mysql` | 用户 token |
| `逆转输赢#标签#偏移` | `POST record/opposite/` | `POST /record/opposite` | 用户 token |
| `所有保赢` | `GET sure/win/all` | `GET /sure/win/all` | 用户 token |
| `加保赢#标签#次数` | `POST sure/win/` | `POST /sure/win` | 用户 token |
| `删保赢#id` | `GET sure/win/{id}/` | `GET /sure/win/{id}` | 用户 token |
| `查保赢#标签` | `GET sure/win/?tag=` | `GET /sure/win?tag=` | 用户 token |
| `联盟管理#联盟号` | `GET user/admin/?unionchoices=` | `GET /user/admin?unionchoices=` | 用户 token |
| `添加管理#` / `删除管理#` | `PUT user/admin/` | `PUT /user/admin` | 用户 token |
| `绑定联络员#` | `POST user/add/openid/` | `POST /user/add/openid` | 用户 token |
| `删除联络员#` | `DELETE user/add/openid/` | `DELETE /user/add/openid` | 用户 token |
| `联盟转移#标签#联盟号` | `PUT union/change/` | `PUT /union/change` | 用户 token |
| `平衡积分#变动#临界` | `PUT all/score/update/` | `PUT /all/score/update` | 用户 token |
| `开战时间` | `GET time/`（仅单聊） | `GET /time` | 用户 token |
| `开始考试` / `开始考试#` / `我选N` | `GET examine/user/` + Redis | **未迁移**，指令不存在，静默不回复 | — |

## 五、与旧版的行为差异

### 有意改掉的问题

1. **`msg_seq` 不再全局共享**。旧代码用模块级 `global _msg_seq` 自增，多人同时发指令时会串号，QQ 侧按 `(msg_id, msg_seq)` 去重，会把不同人的回复判成重复而丢弃。现在每条消息从 1 开始独立计数。
2. **展示文案不再由机器人维护枚举表**。旧代码里 `union_choice` 元组只有 8 项，超出就 `IndexError`；现在直接用后端返回的 `tag__union` 中文标签。
3. **指令解析与取值分离**。旧代码把「去空格后的串」同时用于匹配和取文本，导致 `添加部落#标签#带空格的部落名` 只有在不加空格时才正确。现在匹配用紧凑串，取名字/时间用原串（只归一全角 `#`）。
4. **参数不齐时给用法**，不再一律回「程序错误~」。
5. **`开战时间` 群里也能用**（旧版只在单聊注册这条指令）。
6. **移除写死的开发环境判断**。旧代码有 `if base_file_path == "D:\Python\qqbot"` 只允许特定 openid，现改为 `BOT_ALLOWED_QQ` 白名单。
7. **外部图片地址可配置**。旧代码写死 `119.91.53.206:8005` 与 `:20021`；现在菜单图/引导图支持 URL 或本地文件（本地文件走 base64 上传，不依赖公网图床），日记图支持 `{tag}`/`{page}` 模板，未配置时给明确提示。
8. **`查询部落` 不再输出 `QQ：未绑定` 的假信息**，也不再暴露 QQ 号（该指令是公开查询，群里任何人都能发）。部落信息里的**身份号本身是可点的蓝字**（如 `1042`），点击即发 `查询身份#1042` 查该身份号绑定的部落；一个部落绑了多个身份号时每个都是独立链接，没有绑定身份号则显示「未绑定」且不产生链接。
9. **不存在的指令不回复**。旧代码末尾有一句 `我还不会这个指令，请检查指令~`，群里的闲聊也会触发；现在解析结果为「未知指令」时直接静默，且在换登录态**之前**就拦掉——否则未注册的 QQ 会先收到「这个 QQ 还没有账号」的建号提示，等于对一条不存在的指令回了两次消息。同理，已下线的 `开始考试` / `我选N` / `绑定小程序#` / `解绑小程序` 也一并静默。
10. **身份类指令抬头分开、部落标签本身可点**。`我的身份` 抬头为 `身份号：xxxx`，`查询身份#身份号` 抬头为 `xxxx的部落`（两条互不覆盖）。列表里每个部落的**标签文字本身**就是可点击蓝字（如 `#200RGYQ`），点击即发 `查询部落#标签` 查该行详情——用正文「文字链」`<qqbot-cmd-input>` 而不是底部 keyboard 按钮，因为官方 keyboard 按钮只能堆在消息最底部、且每行最多 5 个合计 25 个，多行部落列表会挤成一团。**单聊/群聊统一用 `cmd-input`**（点击填入输入框，用户再发）：`cmd-enter` 虽能直接发送，但**不支持 `show` 属性**（平台实测报错），而 `show`（外显文字与指令分离）是本项目的硬需求，故弃用 enter。每页 20 个部落，翻页同样是正文里的「上一页 / 下一页」文字链，指令带 `#页码`（如 `查询身份#1042#2`、`我的身份#2`），不带页码默认第一页。消息末尾附一句「点击标签查询部落」。文字链 `text`（点击后发送的指令）里的 `#` 编码为 `%23`；`show`（用户看到的文字）里的 `#` **原样保留**，避免客户端不解码时显示成 `%23`。
    - **每条数据末尾还有一行「登记」文字链**，预输入 `部落对战#自己标签`（点击即带出该行部落自己的标签，对手标签留空由用户补）。这是完整的登记指令——`部落对战#我方标签` 不带对手时，`parse` 得到 `Register { tag, opponent: None }`，后端按本盟匹配返回对手信息。它同样是正文文字链、落在每行末尾（有对战记录的部落是第 4 行，紧跟在部落名 / 标签状态 / 对战信息之后），**不扎堆到底部 keyboard**——20 个部落各一个登记按钮若堆在底部会挤成一团。标签为空的部落不生成登记链，避免发出 `部落对战#` 无效指令。
    - **预输入后补对手标签的情形**：QQ 文字链预输入的指令后面**固定带一个空格**，用户在空格后补对手标签，实际发出的是 `部落对战#我方 #对手`（如 `部落对战#xxx #qwerty`）。`parse_all` 取段内指令时，除了第一个词，还会把后续「空白 + `#` 开头的词」拼回指令（全角 `#` / 井 也归一），这样对手标签不会被当成段尾杂字截掉导致登记错位；「空白 + 非 `#` 」（如「谢谢」）仍照旧截断。身份列表底部有提示：「点『登记』后请补上对手标签再发送」。
11. **一条消息里的多条指令逐条查询、逐条回复**。用户连续点击部落标签 / 身份号链接时，QQ 会把多条指令用**空格**拼在同一条消息里发出来（如 `查询部落#ABC 查询部落#DEF`）。旧解析用 `compact()` 去掉所有空白再按 `#` 切分，这种消息会被挤成 `查询部落#ABC查询部落#DEF`，第一个标签算成 `#ABC查询部落`——结果全错。现在按「空白 + 指令前缀」把一条消息切成多条，逐条解析、逐条查询，每条指令的查询结果各占一条消息（查多少条就发多少条）。
    - 切分点只认「前缀前面是空白」的位置，参数里的同名字样（部落名就叫「我的身份」）不会被误切开；
    - 段尾多余的字（「查询部落#ABC 谢谢」里的「谢谢」）不参与解析，避免标签被拼成 `#ABC谢谢`；
    - 参数允许空格的自由文本指令（`添加部落#` / `添加虫子#` / `部落名字#` / `发布时间#` / `发布40时间#` / `添加管理#`）整段保留，不按空白截断；
    - 夹在中间的闲聊单独成一条并被跳过，不会把同一条消息里的有效指令一起吞掉；
    - 同一条消息里的多条指令**共用一次登录态**（只换一次 token），登录态取失败也只回一次错。
12. **`查询部落` 的回复底部挂 4 个「修改部落状态」按钮**：正常 / 冻结 / 寄生虫 / 未加盟，一行排下。点击即发 `部落状态#标签#编号`（编号与后端 `CLAN_STATUS_LABELS` 一致：`0正常 1冻结 2寄生虫 3未加盟`），走现有的 `SetState` 指令 → `POST /user/update/state`。这里用底部 keyboard 按钮而非正文文字链，因为是针对**这一条**部落的固定几个操作、数量少；多行列表才需要文字链跟随每行。
    - 按钮指令里的标签不带 `#`（与 `register_buttons` 同），由 `command::parse` 统一补上；标签为空时不生成按钮，避免发出无效指令；
    - 点击后仍需用户 token + `修改部落状态` 权限（`Permission::UpdateClanStatus`），后端会按权限与联盟范围校验——没权限的人点了会收到后端拒绝，这是权限体系在起作用，不是按钮的 bug；
    - 系统里**没有「拉黑」状态**（`CLAN_STATUS_LABELS` 只有这 4 种），所以不设拉黑按钮；语义最接近的「寄生虫」已作为第 3 个按钮提供。

### 保留的旧行为

- 成功回复仍带 `**********成功**********` 与 `********橘子科技********` 横幅；群聊文本前仍有一个换行。
- 群聊只响应 @ 消息（`GROUP_AT_MESSAGE_CREATE`），单聊响应 `C2C_MESSAGE_CREATE`。
- 被动回复沿用 `msg_id`：群聊 5 分钟内有效、同一 `msg_id` 最多 5 条；单聊 60 分钟内有效、同一 `msg_id` 最多 4 条。

### 多条回复怎么发出去

官方对被动回复有硬性条数上限（群聊 5 条 / 单聊 4 条），超出报 `40034005`（`msg_id` 已过期）或 `40034128`（被动回复次数超限）；而连点几个标签就可能超过。因此发送层分两段：

- 前 N 条（群聊 5 / 单聊 4）走**被动回复**：带 `msg_id` + 递增的 `msg_seq`；
- 超出部分自动改走**主动消息**：不带 `msg_id` / `msg_seq`，作为兜底把结果补发出去；
- 被动回复失败（过期 / 超限 / 无主动消息权限）时，自动降级为主动消息重发一次；再失败才丢弃该条并记日志，**不影响后续消息**；
- 单条回复发送失败不中断后面的回复，`msg_seq` 按**实际发出**的条数递增（空回复被跳过，不占序号）。

主动消息受频控限制：单关系维度 20 条/分钟，每个好友或群每天 1000 条；未认证机器人另有 Bot 维度限制（单聊 5 QPS + 30 条/分钟，群聊 30 条/分钟）。

### markdown 发送失败时的降级（绝不外泄源码）

自定义 markdown 需要平台开通（沙箱默认可用，正式环境需内邀）；正文文字链统一用支持 `show` 的 `<qqbot-cmd-input>`（`cmd-enter` 不支持 `show`）。发送层按下面顺序逐级降级，**保证任何情况下用户都不会看到 `##`、`**`、`<qqbot-cmd-*>` 这类 markdown 源码**：

1. 原样发 markdown（含底部按钮）；
2. 失败则去掉 `keyboard` 重试（按钮格式 / 权限问题）；
3. 仍失败则去掉正文里的 `<qqbot-cmd-*` 文字链重试——保留 `show` 显示文字，**保住 markdown 排版**；
4. 全失败才转纯文本：`to_plain_text()` 剥掉标题/加粗/分割线等标记、文字链只留 `show` 文字。

`markdown_fallbacks()` 是纯函数，单测锁死「最后一级必须是干净纯文本」这条底线。日志里 `消息发送失败，尝试下一级降级` 那行带原始错误码，可用于判断具体是哪一级被平台拒绝。

### 未迁移：考试模块

`docs/migration.md` 写明数据迁移时跳过了 `app_questionchecked`、`app_answers`、`app_examinerecord`，新库（PostgreSQL `om`）里也确实没有对应表。没有题库就没有可判分的试卷，因此这三条指令在当前系统里**并不存在**，按「不存在的指令不回复」的规则静默处理，不伪造结果也不回话术。若日后要恢复，需要：迁移三张表 → 在 `src/api` 下补 `/examine/user` 与判分接口 → 机器人侧加回 `开始考试` 分支。

## 六、部署

```bash
# 1. 配置（根目录 .env，两个进程共用；也可给 bot 单独一份 bot/.env）
#    BOT_API_KEY=<与后端一致>
#    QQ_APP_ID=<appid>
#    QQ_APP_SECRET=<secret>
#    OM_API_BASE=http://127.0.0.1:8005

# 2. 构建
cargo build --release --workspace

# 3. 启动（两个独立进程）
./target/release/om_backend.exe
./target/release/om_qqbot.exe
```

后端启动后可用下面两条命令自检：

```bash
# 未带凭证应 401
curl -i "http://127.0.0.1:8005/bot/session?qq=1"

# 带凭证应返回 bound 字段
curl -H "x-bot-key: $BOT_API_KEY" "http://127.0.0.1:8005/bot/session?qq=<已绑定openid>"
```

## 七、配置项

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `BOT_API_KEY` | 空 | 必填。与后端一致；留空则 `/bot/*` 关闭 |
| `QQ_APP_ID` / `QQ_APP_SECRET` | 空 | 必填。QQ 开放平台机器人凭证 |
| `OM_API_BASE` | `http://127.0.0.1:8005` | 后端地址 |
| `QQ_INTENTS` | `33554432` | 事件位，群聊+单聊 = `1 << 25` |
| `BOT_HTTP_TIMEOUT_SECS` | `30` | 调后端超时 |
| `BOT_MAX_CONCURRENCY` | `16` | 同时处理的指令数 |
| `BOT_ALLOWED_QQ` | 空 | 白名单，逗号分隔；留空不限制 |
| `BOT_MENU_IMAGE` | 空 | 「指令」回复图片，URL 或本地路径；留空回文字菜单 |
| `BOT_DIARY_IMAGE` | 空 | 日记图片模板，支持 `{tag}`、`{page}` |

## 八、排错

| 现象 | 原因 |
| --- | --- |
| 启动即退出，提示缺少 `QQ_APP_ID` / `BOT_API_KEY` | `.env` 没读到。确认在仓库根目录启动，或 `bot/.env` 存在 |
| 所有指令回「系统繁忙」 | 后端没起、`OM_API_BASE` 不对，或后端 `BOT_API_KEY` 与机器人不一致（日志里是 401） |
| 回「身份验证失败…」 | 用户 token 过期（1 小时）；在 QQ 里重发任意指令即重新取 token |
| 网关反复重连 | 看日志里的 `网关异常`：多为 intents 未开通或 access_token 取不到 |
| 图片发不出 | 本地路径不存在或 URL 不可达；日志有 `读取图片 … 失败` / `上传图片未返回 file_info` |
