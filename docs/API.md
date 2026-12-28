# 接口文档

## 约定

- 所有业务接口返回统一包络：

```json
{ "code": true, "msg": "Ok", "data": {} }
```

  - `code=false` 表示业务失败，`msg` 为可直接展示给用户的中文原因；HTTP 状态仍为 200（与旧 Django 行为一致）。
  - 鉴权失败返回 HTTP 401，`msg` 为「您没有token」或「身份验证失败~」。
- 列表接口的 `data` 是数组，`msg` 为 `"Ok"`。
- 鉴权方式：请求头 `token: <JWT>`；同时兼容 `Authorization: Bearer <JWT>` 与 query `?token=`。
- token 有效期 1 小时，payload 与旧版一致，旧 token 可直接使用。
- 所有路径同时支持带/不带结尾斜杠；并额外提供 `/api/v1` 前缀（如 `/api/v1/record/`）。
- 请求体支持 `application/json` 与 `application/x-www-form-urlencoded`。

## 枚举

| 联盟 `alliance` | 值 | | 部落状态 `status` | 值 |
| --- | --- | --- | --- | --- |
| 积分O盟 | 0 | | 正常 | 0 |
| 橘盟互刷 | 1 | | 冻结 | 1 |
| 积分N盟 | 2 | | 寄生虫 | 2 |
| 积分晋盟 | 3 | | 未加盟 | 3 |
| 黑白不战 | 4 | | | |
| 未加盟 | 5 | | | |
| 积分G盟 | 6 | | | |
| 互刷Z盟 | 7 | | | |

| 结果 `result` | 值 | | 匹配状态 `status` | 值 | | 对比方式 `method` | 值 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 输 | -1 | | 本盟匹配 | 0 | | 默认 | 0 |
| 默认 | 0 | | 对手冻结 | 1 | | 积分 | 1 |
| 赢 | 1 | | 寄生虫 | 2 | | 标签 | 2 |
| 寄生虫 | 2 | | 匹配失败 | 3 | | 连输 | 3 |
| | | | 合作联盟 | 4 | | 保赢 | 4 |

## 健康检查

| 方法 | 路径 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/health` | 否 | 服务版本与当前轮次 |

## 轮次

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/time/` | 是 | - | 当前轮次；超管 / 后台管理员 / 绑定里有正常部落 |
| POST | `/time/` | 是 | `time` | 权限 `add_round`；发布或应急修改 **50 时间**：最新轮次已开启则新建下一轮，否则就地改 |
| GET | `/time/lock/` | 是 | - | 权限 `add_round`；开启下一轮并冻结未活跃超过配置天数的部落（`CLAN_FREEZE_DAYS`，默认 60 天） |
| GET | `/time/jin/` | 是 | - | 查询 **40 时间** |
| POST | `/time/jin/` | 是 | `time` | 权限 `publish_time`；发布或应急修改 40 时间，仅未开启的轮次可改 |
| GET | `/lanren/time/` | 否 | `tag`、`token` | 懒人助手倒计时，`token = md5(反转tag + "juzizhushou")` |

`GET /time/` 返回：

```json
{ "code": true, "msg": "Ok", "data": { "id": 20250831, "time": "2025/08/31 21:00:00", "lock": false, "judge": true } }
```

`POST /time/` 的语义（对齐旧 `TimeSerializer.create`）：

- 最新轮次**已开启**：另起下一轮，默认「未开启」（`lock: true`），返回体额外带 `created: true`。
  这一刻登记、查询、懒人助手仍然按**上一轮**走，直到手动调 `/time/lock/` 开启。
- 最新轮次**未开启**：还没开战，直接改这一轮的时间，返回 `created: false`。
- 轮次 id 就是开战日期（`%Y%m%d`）：新时间早于当前轮 → 拒绝；与当前轮同日 → 就地改时间。

## 部落

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/user/` | 是 | `tag` | 查询并同步联盟状态 |
| PUT | `/user/` | 是 | `tag`、`name`、`statechoices` | 把「未加盟」部落正式登记 |
| GET | `/user/all/` | 否 | - | 正常部落按积分升序（含联络员与 QQ） |
| POST | `/user/update/state/` | 是 | `tag`、`statechoices` | 权限 `update_clan_status` |
| POST | `/user/update/name/` | 是 | `tag`、`name` | 权限 `add_clan` |
| POST | `/user/add/openid/` | 是 | `tag`、`id` | 添加联络员（`id` 为账号 ID） |
| DELETE | `/user/add/openid/` | 是 | `tag`、`openid` | 解除联络员（本人或管理员） |
| PUT | `/union/change/` | 是 | `tag`、`unionchoices` | 转移联盟并重算历史积分 |
| GET | `/tag/{tag}/` | 否 | - | 公开查询部落状态 |

`GET /user/` 返回：

```json
{
  "code": true, "msg": "Ok",
  "data": {
    "tag": "#2Y0LUYQ8", "name": "某部落", "score": 12, "partner_score": 0,
    "union": "积分G盟", "state": "正常",
    "create_time": "2019-06-26", "modify_time": "2025-08-30",
    "openid_set": [ { "id": 1051, "name": null, "qq_set": [ { "qq": "123456" } ] } ]
  }
}
```

## 管理员

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/user/admin/power/` | 是 | - | 权限字典 |
| GET | `/user/admin/` | 是 | `unionchoices`（默认 0） | 某联盟的管理员列表 |
| PUT | `/user/admin/` | 是 | `id`、`name`、`admin_power_ids` | 权限 `add_admin_user`；`admin_power_ids="0"` 表示移除 |

`admin_power_ids` 为逗号分隔的权限 ID；非超管无法授予 4（添加时间）与 8（发布 40 时间）。

## 身份与 QQ

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET\|POST | `/login/` | 否 | `id`、`code` | **网站登录主入口**：身份号 + 登录码（验证码），见下 |
| GET\|POST | `/dev/token/` | 否 | `openid` | 测试阶段身份直登（`DEV_LOGIN=1`），正式环境应关闭 |
| GET | `/openid/` | 是 | - | 当前身份与其部落（含 `admin_power`、`is_lock`） |
| POST | `/openid/delete/` | 是 | `list`（JSON 数组字符串） | 过滤出未绑定正常部落的 openid |
| GET | `/qq/one/` | 否 | `qq` | QQ 机器人反查绑定与当前轮登记 |

### 身份模型：QQ 即身份

系统**没有独立的微信小程序登录**。玩家通过 QQ 机器人与系统交互，QQ 开放平台给出的 openid（群聊 `member_openid` / 单聊 `user_openid`）直接作为账号身份。是否「首次见到就自动建账号」由 `AUTO_CREATE_ACCOUNT` 控制（**默认关闭**）：关闭时未注册的 QQ 会收到注册提示、需由管理员先建号；开启时后端以该 openid 新建账号并写入 `qq_bindings`，之后每次都复用同一账号。复用同一账号时**不需要「绑定」动作，也不需要验证码**——QQ 号本身就是身份。

> 注意：同一真人用户在不同群里的 `member_openid` 不同，单聊又是 `user_openid`，QQ 开放平台本身如此。若需要「换身份」或「跨群同一身份」，后续可在 `qq_bindings` 上做人工映射，当前版本不提供自助绑定/解绑指令。

### 网站登录：身份号 + 登录码 `GET|POST /login/`

浏览器管理端的正式登录方式。登录码（验证码）只能由 **QQ 私聊机器人发送「登录」** 获取。

| 参数 | 说明 |
| --- | --- |
| `id` | 身份号（纯数字，即 `accounts.id`）；不记得可在机器人发「我的身份」查看 |
| `code` | 6 位登录码，**不区分大小写**，前后空格自动去掉 |

登录码规则：

- 6 位，字母与数字混合，剔除 `I`/`L`/`O`/`0`/`1` 等手抄易混字符；
- 有效期 **5 分钟**，**一条只能用一次**；
- 同一身份再次获取时，之前未用的码立即作废（同时只有一条有效）；
- 连续输错 **5 次**，该码作废，需重新获取。

成功返回与其它端一致的会话体（不含 `dev` 标记）：

```json
{ "code": true, "msg": "Ok", "data": { "token": "...", "openid": 1202, "name": "0盟*1202*", "admin_power": [2,3,5,6], "is_lock": false } }
```

失败文案（`code=false`，HTTP 200）：

| 情况 | 文案 |
| --- | --- |
| 身份号非数字 / 不存在 | 身份号或登录码不正确 |
| 无有效码（未获取、已用、已过期、已作废） | 登录码不正确或已过期，请私聊 QQ 机器人发送「登录」重新获取 |
| 码不匹配 | 登录码不正确，请检查后重试 |
| 连错 5 次 | 登录码输错次数过多，请私聊 QQ 机器人发送「登录」重新获取 |
| 缺参数 | 请输入身份号 / 请输入登录码 |

### 测试阶段身份直登 `GET|POST /dev/token/`

浏览器管理端在身份体系接入前，开一条直登通道：填身份号就换 token。

条件只有一个：`.env` 里 `DEV_LOGIN=1`。**不限定来源地址**——手机、其他电脑都能用。关闭则一律 403「服务端未开启身份直登（DEV_LOGIN=0）」。

| 参数 | 说明 |
| --- | --- |
| `openid` | 三种形态：`#TAG`（取该部落第一个联络员）、纯数字（账号 ID）、其他字符串（按已有 openid 精确匹配） |

三种形态都**只接受已存在的身份**，不会新建账号——打错一位数字会得到「找不到该身份」，而不是库里多一条空账号。

```json
{ "code": true, "msg": "Ok", "data": { "token": "...", "openid": 1202, "name": "0盟*1202*", "admin_power": [2,3,5,6], "is_lock": false, "dev": true } }
```

`dev: true` 表示本次会话来自直登通道，前端据此显示测试阶段提示。

> **这不是鉴权。** 开启期间，凡是能访问到服务的人都能冒充任意身份，包括管理员。
> 只在内网测试时开启，正式环境必须 `DEV_LOGIN=0`；OAuth 上线后这条通道整体关闭。
> 每次直登都会在日志里留一行 `身份直登 ip=… account=…`，便于事后追溯。

## 机器人专用接口

QQ 机器人不直连数据库，也不持有 `JWT_SECRET`。这一组接口用**服务凭证**鉴权（请求头 `x-bot-key`，对应配置 `BOT_API_KEY`），不校验用户 token。

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/bot/session` | 服务凭证 | `qq` | QQ openid → 账号身份 + 短期用户 token；未注册账号按 `AUTO_CREATE_ACCOUNT` 决定自动建号或返回提示 |
| GET | `/bot/clan` | 服务凭证 | `tag` | 公开查部落，返回结构与 `/user/` 一致 |
| GET\|POST | `/bot/login-code` | 服务凭证 | `id` | 为身份生成 6 位网站登录码，返回 `{ code, expires_in_minutes }` |

- `qq` 实际是 QQ 侧 openid：群聊为 `member_openid`，单聊为 `user_openid`，二者不同。
- `BOT_API_KEY` 留空时这两个接口一律 401「机器人接口未启用」。
- 凭证比较为定长常量时间比较，避免按字节短路泄露前缀。

`GET /bot/session` 返回（自动建号时 `created=true`，否则为 `false`）：

```json
{ "code": true, "msg": "Ok", "data": { "created": false, "account_id": 1055, "openid": "ochvo5…", "nickname": "折戟沉沙", "token": "eyJ0eXAi…" } }
```

## 登记（核心）

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| POST | `/record/` | 是 | `tag`、`opponent_tag` | 登记；必须为本部落联络员 |
| GET | `/record/` | 是 | `tag`、`type` | `type=0` 全部，`2` 仅合作联盟，其他排除合作联盟 |
| POST | `/record/delete/` | 是 | `tag` | 删除当前轮登记并回滚积分；权限 `delete_record` |
| POST | `/record/opposite/` | 是 | `tag`、`time_offset`（偏移 0~2）或 `round_id`（指定已开启轮次号） | 逆转一条对战结果，双方记录的逆转次数各 +1；权限 `update_score` |
| GET | `/record/now/time/` | 是 | - | 当前轮全部登记 |
| GET | `/openid/record/` | 是 | - | 我绑定的正常部落的当前轮登记 |
| GET | `/find/record/` | 否 | `tag` | `data=true` 表示无异常记录 |
| GET | `/score/change/` | 是 | - | 最近 10 条积分修正 |
| POST | `/score/change/` | 是 | `tag`、`score`、`time_offset` | 权限 `update_score`；`score=0` 表示撤销 |

登记成功返回：

```json
{
  "code": true, "msg": "修改成功~",
  "data": {
    "id": 164728, "tag": "#TEST0001", "time": 20250831,
    "historical_score": 10, "create_time": "2025-08-31",
    "state": "合作联盟", "result": "赢", "method": "标签",
    "opponent_clan": { "tag": "#TESTBZ01", "name": "对手", "union": "黑白不战", "state": "正常" },
    "opponent_score": 0, "opponent_last_state": "无记录",
    "losenum": [0, 1], "my_clan_name": "我方部落", "is_bzlm": true,
    "scorechange": { "record": { "tag": "#TEST0001" }, "score": 2, "create_time": "2025-08-31T20:00:00" }
  }
}
```

`scorechange` 仅在存在积分修正时出现。

## 逆转券

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/sure/win/` | 是 | `tag` | 该部落最近 10 张 |
| POST | `/sure/win/` | 是 | `my_tag`、`num` | 权限 `add_worm` |
| GET | `/sure/win/all` | 是 | - | 未使用券按部落聚合并按数量降序 |
| GET | `/sure/win/{pk}/` | 是 | - | 删除单张；权限 `add_worm` |

## 数据修复

| 方法 | 路径 | 鉴权 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/init/mysql/` | 否 | - | 预留占位接口 |
| POST | `/init/mysql/` | 是 | `tag` | 重算单个部落的积分链路 |
| PUT | `/all/score/update/` | 是 | `update_score`、`max_score` | 权限 `add_admin_user`；按联盟批量调分 |

## 其他

| 方法 | 路径 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/apk/num/` | 否 | APK 版本号与下载地址 |
