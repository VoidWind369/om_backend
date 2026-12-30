//! 指令执行：把解析结果翻译成后端调用，再把结果排版成回复。
//!
//! 所有数据都来自 om_backend，机器人不再查询任何数据库。
//! 展示用的枚举文案（联盟、状态、结果、比对方式）一律用后端回传的
//! 中文标签，不在机器人里重复维护一份映射表——旧代码那份 `union_choice`
//! 元组就是漏项时直接 IndexError 的隐患。

use std::sync::Arc;

use reqwest::Method;
use serde_json::Value;

use crate::backend::{Backend, BackendError, Session};
use crate::command::{self, Command};
use crate::config::Config;
use crate::qq::{Api, Chat, IncomingMessage};
use crate::reply::{cmd_link, piece, piece_or, Button, Reply};

pub struct Handler {
    api: Arc<Api>,
    backend: Backend,
    config: Arc<Config>,
}

impl Handler {
    pub fn new(api: Arc<Api>, backend: Backend, config: Arc<Config>) -> Self {
        Self {
            api,
            backend,
            config,
        }
    }

    pub fn api(&self) -> &Arc<Api> {
        &self.api
    }

    /// 处理一条消息，返回需要依次发出的回复
    ///
    /// 一条消息里可能带**多条**指令：用户在 QQ 里连点部落标签 / 身份号链接时，
    /// 客户端会把多条指令用空格拼在同一条消息里发出来
    /// （例如「查询部落#ABC 查询部落#DEF」）。这里逐条解析、逐条执行，
    /// 每条指令的查询结果各占一条消息。
    pub async fn handle(&self, message: &IncomingMessage) -> Vec<Reply> {
        if !self.config.is_allowed(&message.qq) {
            tracing::info!(qq = %message.qq, "QQ 不在白名单，忽略");
            return Vec::new();
        }

        // 不存在的指令逐条跳过：不能因为夹了一句闲聊就把同一条消息里的
        // 有效指令一起吞掉；但全是无效指令时仍然一条都不回。
        let commands: Vec<Command> = command::parse_all(&message.content)
            .into_iter()
            .filter(|cmd| !is_absent_command(cmd))
            .collect();

        if commands.is_empty() {
            tracing::debug!(
                qq = %message.qq,
                content = %message.content,
                "不是已知指令，忽略"
            );
            return Vec::new();
        }

        let is_group = matches!(message.chat, Chat::Group { .. });
        let mut replies: Vec<Reply> = Vec::new();
        // 登录态只取一次：本条消息里的多条指令共用同一个身份
        let mut session: Option<Session> = None;
        // 登录态取失败时只回一次错，不对每条指令各回一遍
        let mut session_failed = false;

        for cmd in commands {
            // 不需要登录态的几类：看菜单、查部落、日记、群聊里的「只能私聊」提示
            match &cmd {
                Command::Menu => {
                    replies.extend(self.menu());
                    continue;
                }
                Command::AdminMenu => {
                    replies.extend(self.admin_menu());
                    continue;
                }
                Command::MemberMenu => {
                    replies.extend(self.member_menu());
                    continue;
                }
                // 用法提示纯本地生成，不需要身份/后端：免登录直接回，
                // 否则缺参指令在未注册或后端不可达时会被「系统繁忙」吞掉提示
                Command::Invalid { hint } => {
                    replies.push(Reply::text(*hint));
                    continue;
                }
                Command::ClanInfo { tag } => {
                    let result = match self.backend.clan(tag).await {
                        Ok(data) => vec![Reply::with_buttons(
                            self.render_clan(&data, is_group),
                            Self::clan_state_buttons(&data),
                        )],
                        Err(err) => self.fail(err),
                    };
                    replies.extend(result);
                    continue;
                }
                // 日记由机器人本地渲染，数据走只读通道，不需要登录态
                Command::Diary { tag, page } => {
                    replies.extend(self.diary(tag, page.as_deref()).await);
                    continue;
                }
                // 登录码只能私聊取：群聊里直接回提示，不必先去查身份
                Command::Login if is_group => {
                    replies.push(Reply::text("登录码要私聊获取：请单聊我发「登录」~"));
                    continue;
                }
                // 开战时间只能私聊取：群聊里直接回提示，不查后端、不吐出开战信息
                Command::BattleTime if is_group => {
                    replies.push(Reply::text("开战时间要私聊获取：请单聊我发「开战时间」~"));
                    continue;
                }
                _ => {}
            }

            // 其余指令都需要身份；QQ 号即身份，但需先在 qq_bindings 中存在
            // （未注册会收到提示），因此先取登录态
            if session_failed {
                continue;
            }
            if session.is_none() {
                match self.backend.session(&message.qq).await {
                    Ok(fetched) => session = Some(fetched),
                    Err(err) => {
                        replies.extend(self.fail(err));
                        session_failed = true;
                        continue;
                    }
                }
            }
            let Some(fetched) = session.as_ref() else {
                continue;
            };
            tracing::debug!(
                qq = %message.qq,
                account_id = fetched.account_id,
                created = fetched.created,
                "解析到发送者身份"
            );

            // 私聊「登录」：只要身份，不占用用户 token，也不受设备锁限制
            if matches!(cmd, Command::Login) {
                replies.extend(self.login(fetched.account_id).await);
                continue;
            }

            let Some(token) = fetched.token.clone() else {
                replies.extend(self.fail(BackendError::Unauthorized));
                session_failed = true;
                continue;
            };

            replies.extend(self.execute(&cmd, &token, &message.qq, is_group).await);
        }

        replies
    }

    /// 私聊「登录」：为该身份生成网站登录码（6 位，5 分钟有效）
    async fn login(&self, account_id: Option<i64>) -> Vec<Reply> {
        let Some(account_id) = account_id else {
            return self.fail(BackendError::Unauthorized);
        };
        match self.backend.login_code(account_id).await {
            Ok((code, ttl)) => vec![Reply::text(format!(
                "登录码：{code}\n网站地址：{}\n{ttl} 分钟内有效，请到网站登录页填写（不区分大小写）。",
                self.config.web_login_url
            ))],
            Err(err) => self.fail(err),
        }
    }

    /// 指令主菜单：4 个无参按钮直接发送，2×2 排布。
    ///
    /// 「管理指令 / 成员指令 / 登录 / 我的身份」全是无参指令，用 `Button::new`
    /// 单聊点击直接发送；正文只给「管理指令 / 成员指令」两条大类写说明
    /// （辅助类登录、我的身份的说明是多余的，不写）。
    fn menu(&self) -> Vec<Reply> {
        let content = format!(
            "## 指令菜单\n\n点击下方按钮进入对应分类。\n\n管理指令 — 改动数据 / 管理信息（{} 条）\n成员指令 — 登记 + 日常查询（{} 条）",
            command::ADMIN_COMMANDS.len(),
            command::MEMBER_COMMANDS.len()
        );
        let mut buttons = vec![
            Button::new("管理指令", "管理指令"),
            Button::new("成员指令", "成员指令"),
        ];
        // 辅助类只生成按钮，不写说明（说明是多余的）
        buttons.extend(Self::command_buttons(command::ASSIST_COMMANDS));
        vec![Reply::with_buttons_per_row(content, buttons, 2)]
    }

    /// 三元组 (指令名, 指令, 说明) 列表转按钮：无参用 `new` 直接发送，
    /// 带参（以 `#` 结尾）用 `fill` 只填输入框。主菜单的辅助类都是无参。
    fn command_buttons(items: &[(&str, &str, &str)]) -> Vec<Button> {
        items
            .iter()
            .map(|(label, cmd, _)| {
                if cmd.ends_with('#') {
                    Button::fill(*label, *cmd)
                } else {
                    Button::new(*label, *cmd)
                }
            })
            .collect()
    }

    /// 指令列表排版，参考部落列表的「每条一块」结构：每条前面用 `***` 分割，
    /// 指令名独占一行（文字链），说明另起一行。指令只有「名字 + 说明」两项，
    /// 不像部落后接标签/状态/对战多行，所以这里每条只排两行，不照抄字段。
    fn command_link_lines(items: &[(&str, &str, &str)]) -> String {
        items
            .iter()
            .map(|(label, cmd, desc)| format!("\n\n***\n\n{}\n{desc}", cmd_link(cmd, label, false)))
            .collect()
    }

    /// 分类菜单：参照部落列表的块式列表，不用编号、不用底部按钮（不扎堆）。
    fn category_menu(title: &str, items: &[(&str, &str, &str)]) -> Vec<Reply> {
        let content = format!(
            "## {title}\n\n共 {} 条，点击指令填入输入框，补全参数后发送。{}\n\n***",
            items.len(),
            Self::command_link_lines(items)
        );
        vec![Reply::text(content)]
    }

    /// 管理指令二级菜单：正文文字链 + 说明，一页列全
    fn admin_menu(&self) -> Vec<Reply> {
        Self::category_menu("管理指令", command::ADMIN_COMMANDS)
    }

    /// 成员指令二级菜单：正文文字链 + 说明，一页列全
    fn member_menu(&self) -> Vec<Reply> {
        Self::category_menu("成员指令", command::MEMBER_COMMANDS)
    }

    /// 对战日记：后端只给数据，机器人本地渲染 PNG 后二进制直传
    async fn diary(&self, tag: &str, page: Option<&str>) -> Vec<Reply> {
        let data = match self.backend.record(tag, page.unwrap_or("0")).await {
            Ok(data) => data,
            Err(err) => return self.fail(err),
        };
        let records = data.as_array().cloned().unwrap_or_default();
        match crate::image::record::record_image(&records, crate::image::record::DEFAULT_SIZE) {
            Ok(bytes) => vec![Reply::image(bytes)],
            Err(err) => {
                tracing::error!(error = %err, "生成对战日记图片失败");
                vec![Reply::text("日记图片生成失败，请稍后再试~")]
            }
        }
    }

    fn fail(&self, err: BackendError) -> Vec<Reply> {
        match err {
            BackendError::Biz(msg) => vec![Reply::text(msg)],
            BackendError::Unauthorized => vec![Reply::text("身份验证失败，请稍后再试~")],
            BackendError::Unavailable(detail) => {
                tracing::error!(error = %detail, "后端接口不可用");
                vec![Reply::text("系统繁忙，请稍后再试~")]
            }
        }
    }

    async fn execute(&self, command: &Command, token: &str, qq: &str, is_group: bool) -> Vec<Reply> {
        match command {
            Command::Menu
            | Command::AdminMenu
            | Command::MemberMenu
            | Command::ClanInfo { .. }
            | Command::Diary { .. }
            | Command::Login => Vec::new(),

            Command::Register { tag, opponent } => {
                self.register(token, tag, opponent.as_deref()).await
            }

            Command::Me { page } => {
                let data = match self
                    .backend
                    .get("qq/one", token, &[("qq", qq.to_string())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                // 「我的身份」抬头写身份号本身；每行挂「查询」文字链，翻页前缀「我的身份#N」
                let content = Self::render_me(&data, MeTitle::Mine, *page, "我的身份", is_group);
                vec![Reply::text(content)]
            }

            Command::QueryIdentity { id, page } => {
                let data = match self
                    .backend
                    .get("qq/one", token, &[("id", id.clone())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                // 「查询身份」抬头写「xxxx的部落」；翻页前缀「查询身份#id#N」
                let prefix = format!("查询身份#{id}");
                let content =
                    Self::render_me(&data, MeTitle::Of(id.clone()), *page, &prefix, is_group);
                vec![Reply::text(content)]
            }

            Command::Permissions => {
                let data = match self.backend.get("user/admin/power", token, &[]).await {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let mut out = String::from("## 权限编号\n");
                for item in data.as_array().cloned().unwrap_or_default() {
                    out.push_str(&format!(
                        "\n**{}**：{}\n",
                        piece(&item, "/id"),
                        piece(&item, "/name")
                    ));
                }
                vec![Reply::text(out)]
            }

            Command::AddClan { tag, name, worm } => {
                let data = match self
                    .backend
                    .submit(
                        Method::PUT,
                        "user",
                        token,
                        &[
                            ("tag", tag.clone()),
                            ("name", name.clone()),
                            ("statechoices", if *worm { "2" } else { "0" }.to_string()),
                        ],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "标签：{}\n名字：{}\n状态：{}\n",
                    piece(&data, "/tag"),
                    piece(&data, "/name"),
                    piece(&data, "/state")
                ))]
            }

            Command::ReRegister { tag } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::POST,
                        "record/delete",
                        token,
                        &[("tag", tag.clone())],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("『{tag}』记录已删除，重新登记即可。\n"))]
            }

            Command::SetState { tag, state } => {
                let data = match self
                    .backend
                    .submit(
                        Method::POST,
                        "user/update/state",
                        token,
                        &[("tag", tag.clone()), ("statechoices", state.clone())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "部落标签：{}\n部落名字：{}\n现在状态：{}\n",
                    piece(&data, "/tag"),
                    piece(&data, "/name"),
                    piece(&data, "/state")
                ))]
            }

            Command::SetName { tag, name } => {
                let data = match self
                    .backend
                    .submit(
                        Method::POST,
                        "user/update/name",
                        token,
                        &[("tag", tag.clone()), ("name", name.clone())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "部落标签：{}\n部落名字：{}\n",
                    piece(&data, "/tag"),
                    piece(&data, "/name")
                ))]
            }

            Command::AdjustScore { tag, offset, score } => {
                let data = match self
                    .backend
                    .submit(
                        Method::POST,
                        "score/change",
                        token,
                        &[
                            ("tag", tag.clone()),
                            ("time_offset", offset.clone().unwrap_or_else(|| "0".into())),
                            ("score", score.clone().unwrap_or_else(|| "0".into())),
                        ],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "部落标签：{tag}\n积分变动：{}\n",
                    piece(&data, "/score")
                ))]
            }

            Command::OpenBattle => {
                if let Err(err) = self.backend.get("time/lock", token, &[]).await {
                    return self.fail(err);
                }
                vec![Reply::text("开启新一轮部落战，登记功能已开放~\n")]
            }

            Command::PublishTime { time, is_40 } => {
                let path = if *is_40 { "time/jin" } else { "time" };
                let data = match self
                    .backend
                    .submit(Method::POST, path, token, &[("time", time.clone())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "人数：50人\n轮数：{}\n时间：{}\n",
                    piece(&data, "/id"),
                    piece(&data, "/time")
                ))]
            }

            Command::RefreshScore { tag } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::POST,
                        "init/mysql",
                        token,
                        &[("tag", tag.clone())],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("『{tag}』更新成功~\n"))]
            }

            Command::Reverse { tag, offset } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::POST,
                        "record/opposite",
                        token,
                        &[
                            ("tag", tag.clone()),
                            ("time_offset", offset.clone().unwrap_or_else(|| "0".into())),
                        ],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("『{tag}』逆转输赢成功~\n"))]
            }

            Command::ReverseRound { tag, round } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::POST,
                        "record/opposite",
                        token,
                        &[("tag", tag.clone()), ("round_id", round.clone())],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("『{tag}』逆转轮次成功~\n"))]
            }

            Command::AllTickets => {
                let data = match self.backend.get("sure/win/all", token, &[]).await {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let mut out = String::from("## 所有保赢\n\n标签 | 名字 | 联盟 | 次数\n");
                for item in data.as_array().cloned().unwrap_or_default() {
                    // 行首 # 同样需要转义，否则被 QQ markdown 当成标题
                    out.push_str(&format!(
                        "\n\\{} | {} | {} | **{}**\n",
                        piece(&item, "/tag__tag"),
                        piece(&item, "/tag__name"),
                        piece(&item, "/tag__union"),
                        piece(&item, "/num")
                    ));
                }
                vec![Reply::text(out)]
            }

            Command::AddTicket { tag, num } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::POST,
                        "sure/win",
                        token,
                        &[("my_tag", tag.clone()), ("num", num.clone())],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("『{tag}』逆转券添加{num}次成功~\n"))]
            }

            Command::DeleteTicket { id } => {
                if let Err(err) = self
                    .backend
                    .get(&format!("sure/win/{id}"), token, &[])
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("id为『{id}』删除成功~\n"))]
            }

            Command::QueryTicket { tag } => {
                let data = match self
                    .backend
                    .get("sure/win", token, &[("tag", tag.clone())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let tickets = data.as_array().cloned().unwrap_or_default();
                if tickets.is_empty() {
                    return vec![Reply::text("该部落没有逆转券~")];
                }
                let first = &tickets[0];
                let mut out = format!(
                    "## 保赢明细\n\n**部落标签**：{}\n**部落名字**：{}\n**部落状态**：{}\n**部落联盟**：{}",
                    piece(first, "/tag/tag"),
                    piece(first, "/tag/name"),
                    piece(first, "/tag/state"),
                    piece(first, "/tag/union")
                );
                out.push_str("\n\n***\n\nid | 添加日期 | 使用日期\n");
                for item in &tickets {
                    let used = piece(item, "/time");
                    out.push_str(&format!(
                        "\n{} | {} | {}\n",
                        piece(item, "/id"),
                        piece(item, "/create_time"),
                        if used.is_empty() { "待用".to_string() } else { used }
                    ));
                }
                vec![Reply::text(out)]
            }

            Command::RemoveAdmin { id } => {
                let data = match self
                    .backend
                    .submit(
                        Method::PUT,
                        "user/admin",
                        token,
                        &[("id", id.clone()), ("admin_power_ids", "0".to_string())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "管理【{}】删除成功~\n",
                    piece(&data, "/name")
                ))]
            }

            Command::AddAdmin { id, name, powers } => {
                let data = match self
                    .backend
                    .submit(
                        Method::PUT,
                        "user/admin",
                        token,
                        &[
                            ("id", id.clone()),
                            ("name", name.clone()),
                            ("admin_power_ids", powers.clone()),
                        ],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "名字：{}\n联盟：{}\n权限：\n{}\n",
                    piece(&data, "/name"),
                    piece(&data, "/union"),
                    render_power_list(&data, "/admin_power")
                ))]
            }

            Command::ListAdmins { alliance } => {
                let data = match self
                    .backend
                    .get("user/admin", token, &[("unionchoices", alliance.clone())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let admins = data.as_array().cloned().unwrap_or_default();
                if admins.is_empty() {
                    return vec![Reply::text("该联盟无管理")];
                }
                let mut out = format!(
                    "## 联盟管理\n\n**所属联盟**：{}\n",
                    piece(&admins[0], "/union")
                );
                for item in &admins {
                    out.push_str(&format!(
                        "\n***\n\n**{}**[{}]\n{}\n",
                        piece(item, "/name"),
                        piece(item, "/openid"),
                        render_power_list(item, "/admin_power")
                    ));
                }
                vec![Reply::text(out)]
            }

            Command::AddContact { account_id, tag } => {
                let data = match self
                    .backend
                    .submit(
                        Method::POST,
                        "user/add/openid",
                        token,
                        &[("tag", tag.clone()), ("id", account_id.clone())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "标签：{}\n身份：{}\n",
                    piece(&data, "/tag"),
                    piece(&data, "/id")
                ))]
            }

            Command::RemoveContact { account_id, tag } => {
                let data = match self
                    .backend
                    .submit(
                        Method::DELETE,
                        "user/add/openid",
                        token,
                        &[("tag", tag.clone()), ("openid", account_id.clone())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::text(format!(
                    "标签：{}\n身份：{}\n",
                    piece(&data, "/tag"),
                    piece(&data, "/openid")
                ))]
            }

            Command::ChangeAlliance { tag, alliance } => {
                if let Err(err) = self
                    .backend
                    .submit(
                        Method::PUT,
                        "union/change",
                        token,
                        &[("tag", tag.clone()), ("unionchoices", alliance.clone())],
                    )
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::text(format!("{tag}部落转移成功~\n"))]
            }

            Command::BalanceScore { delta, max } => {
                let data = match self
                    .backend
                    .submit(
                        Method::PUT,
                        "all/score/update",
                        token,
                        &[("update_score", delta.clone()), ("max_score", max.clone())],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![
                    Reply::text("开始平衡积分~"),
                    Reply::text(format!(
                        "积分变动：{delta}\n临界积分：{max}\n联盟：{}\n",
                        piece(&data, "/union")
                    )),
                ]
            }

            Command::BattleTime => {
                let data = match self.backend.get("time", token, &[]).await {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let judge = data
                    .get("judge")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let starts_at = piece(&data, "/time");
                let mut out = format!(
                    "## 开战时间\n\n**人数**：50人\n**轮数**：{}\n**时间**：{}\n\n***\n\n**比大小**\nZ盟：{}\n橘盟：{}\n",
                    piece(&data, "/id"),
                    starts_at,
                    if judge { "小" } else { "大" },
                    if judge { "大" } else { "小" }
                );
                if hour_of(&starts_at) < 12 {
                    out.push_str("\nPs:注意时间是早上~\n");
                }
                vec![Reply::text(out)]
            }

            Command::Invalid { hint } => vec![Reply::text(*hint)],
            // 不存在的指令不回复。handle() 已在进后端前拦掉，这里兜底防漏。
            Command::Unknown => Vec::new(),
        }
    }

    /// 登记：单独拿出来是因为排版分支最多
    async fn register(
        &self,
        token: &str,
        tag: &str,
        opponent: Option<&str>,
    ) -> Vec<Reply> {
        let mut params = vec![("tag", tag.to_string())];
        if let Some(opponent) = opponent {
            params.push(("opponent_tag", opponent.to_string()));
        }

        let data = match self
            .backend
            .submit(Method::POST, "record", token, &params)
            .await
        {
            Ok(data) => data,
            Err(err) => return self.fail(err),
        };

        let buttons = Self::register_buttons(&data);
        vec![Reply::with_buttons(self.render_register(&data), buttons)]
    }

    /// 我方/对方各挂一个「查询部落」指令按钮；标签为空时不生成无效指令。
    /// 指令里的标签不带 `#`，`command::parse` 会统一补上。
    fn register_buttons(data: &Value) -> Vec<Button> {
        let mut buttons = Vec::new();
        let my_tag = piece(data, "/tag").trim_start_matches('#').to_string();
        if !my_tag.is_empty() {
            buttons.push(Button::new("查我方部落", format!("查询部落#{my_tag}")));
        }
        let opponent_tag = piece(data, "/opponent_clan/tag")
            .trim_start_matches('#')
            .to_string();
        if !opponent_tag.is_empty() {
            buttons.push(Button::new("查对方部落", format!("查询部落#{opponent_tag}")));
        }
        buttons
    }

    fn render_register(&self, data: &Value) -> String {
        let state = piece(data, "/state");
        let mut out = String::from("## 部落对战\n\n");

        out.push_str(&format!("**我方标签**：{}\n", piece(data, "/tag")));
        out.push_str(&format!("**我方名字**：{}\n", piece(data, "/my_clan_name")));
        out.push_str(&format!(
            "**对手标签**：{}\n",
            piece(data, "/opponent_clan/tag")
        ));
        out.push_str(&format!(
            "**对手名字**：{}\n",
            piece(data, "/opponent_clan/name").replace('.', "。")
        ));
        out.push_str(&format!(
            "**对手联盟**：{}\n",
            piece(data, "/opponent_clan/union")
        ));
        out.push_str(&format!("**对战结果**：{}\n", piece(data, "/result")));
        out.push_str(&format!("**当前轮数**：{}\n", piece(data, "/time")));
        out.push_str(&format!("**对战状态**：{state}\n"));

        if state == "本盟匹配" || state == "合作联盟" {
            out.push_str(&format!(
                "**连输次数**：{}：{}\n",
                piece(data, "/losenum/0"),
                piece(data, "/losenum/1")
            ));

            let union = piece(data, "/opponent_clan/union");
            if state == "本盟匹配" && (union == "互刷Z盟" || union == "橘盟互刷") {
                out.push_str(&format!("**输赢方式**：比{}\n", piece(data, "/method")));
            } else {
                out.push_str(&format!(
                    "**上轮积分**：{}：{}\n",
                    piece(data, "/historical_score"),
                    piece_or(data, "/opponent_score", "0")
                ));
            }

            if data
                .get("scorechange")
                .map(|value| !value.is_null())
                .unwrap_or(false)
            {
                out.push_str(&format!(
                    "**积分变动**：{}\n",
                    piece(data, "/scorechange/score")
                ));
            }

            out.push_str("\n***\n\n**注意**\n");
            out.push_str(&format!(
                "对手上轮匹配：{}\n",
                piece(data, "/opponent_last_state")
            ));
        }

        out
    }

    /// 查询部落回复底部的「修改部落状态」按钮：正常/冻结/寄生虫/未加盟。
    ///
    /// 状态码与后端 `clan_status_label` / `部落状态#标签#编号` 完全一致。
    /// 指令里的标签不带 `#`，`command::parse` 会统一补上（与 register_buttons 同）。
    /// 标签为空时不生成按钮，避免发「部落状态##1」这种无效指令。
    fn clan_state_buttons(data: &Value) -> Vec<Button> {
        const STATES: [(&str, &str); 4] = [
            ("正常", "0"),
            ("冻结", "1"),
            ("寄生虫", "2"),
            ("未加盟", "3"),
        ];

        let tag = piece(data, "/tag")
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_string();
        if tag.is_empty() {
            return Vec::new();
        }
        STATES
            .iter()
            .map(|(label, code)| Button::new(*label, format!("部落状态#{tag}#{code}")))
            .collect()
    }

    fn render_clan(&self, data: &Value, is_group: bool) -> String {
        let mut out = String::from("## 部落信息\n\n");
        out.push_str(&format!("**部落标签**：{}\n", piece(data, "/tag")));
        out.push_str(&format!("**部落名字**：{}\n", piece(data, "/name")));
        out.push_str(&format!("**部落积分**：{}\n", piece(data, "/score")));
        out.push_str(&format!("**合作积分**：{}\n", piece(data, "/partner_score")));
        out.push_str(&format!("**所属联盟**：{}\n", piece(data, "/union")));
        out.push_str(&format!("**部落状态**：{}\n", piece(data, "/state")));
        out.push_str(&format!("**加盟时间**：{}\n", piece(data, "/create_time")));

        // 身份号：每个都做成可点击文字链，点一下即查该身份号绑定的部落
        let ids = data
            .get("openid_set")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if ids.is_empty() {
            out.push_str("**身份号**：未绑定\n");
        } else {
            let links: Vec<String> = ids
                .iter()
                .map(|item| {
                    let id = piece(item, "/id");
                    if id.is_empty() {
                        String::new()
                    } else {
                        // show 就是身份号本身，点击发「查询身份#身份号」
                        cmd_link(&format!("查询身份#{id}"), &id, is_group)
                    }
                })
                .filter(|link| !link.is_empty())
                .collect();
            if links.is_empty() {
                out.push_str("**身份号**：未绑定\n");
            } else {
                out.push_str(&format!("**身份号**：{}\n", links.join(" | ")));
            }
        }

        out
    }

    /// 渲染身份对应的部落列表：部落标签本身是可点击文字链，点标签即查该行。
    ///
    /// 两条指令抬头不同：我的身份 → `## 身份号：xxxx`；查询身份号 → `## xxxx的部落`。
    /// 用文字链而非底部 keyboard 按钮——按钮只能堆在消息底部（官方限制），
    /// 文字链能落在正文每一行，且没有「每行5个、最多5行、合计25个」的数量上限。
    /// 每页 20 个部落，翻页同样用正文里的「上一页 / 下一页」文字链；
    /// 消息末尾统一附一句「点击标签查询部落」的说明。
    fn render_me(
        data: &Value,
        title: MeTitle,
        page: Option<usize>,
        page_cmd_prefix: &str,
        is_group: bool,
    ) -> String {
        const PAGE_SIZE: usize = 20;

        let id = piece(data, "/openid/id");
        let mut out = match &title {
            MeTitle::Mine => format!(
                "## 身份号：{}",
                if id.is_empty() { "未绑定" } else { &id }
            ),
            MeTitle::Of(query_id) => format!(
                "## {}的部落",
                if query_id.is_empty() { "我" } else { query_id }
            ),
        };

        let users = data
            .pointer("/openid/user")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if users.is_empty() {
            out.push_str("\n\n该身份号没有绑定部落，请联系管理绑定~");
            return out;
        }

        let total_pages = (users.len() + PAGE_SIZE - 1) / PAGE_SIZE;
        let current = page.unwrap_or(1).clamp(1, total_pages);
        let start = (current - 1) * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(users.len());

        for item in &users[start..end] {
            out.push_str("\n\n***\n\n");
            // 部落名独占一行
            out.push_str(&format!("**{}**\n", piece(item, "/name")));
            // 第二行：部落标签本身是可点击文字链，点标签即查该行部落；
            // 后面跟状态与联盟，保持原来「标签 | 状态 | 联盟」的一行结构
            out.push_str(&format!(
                "{} | {} | {}\n",
                Self::tag_link(item, is_group),
                piece(item, "/state"),
                piece(item, "/union")
            ));

            let has_record = item
                .get("now_record")
                .map(|value| !value.is_null())
                .unwrap_or(false);
            if has_record {
                let result = if piece(item, "/now_record/state") == "寄生虫" {
                    "寄生虫".to_string()
                } else {
                    piece(item, "/now_record/result")
                };
                out.push_str(&format!(
                    "本轮对战：{}（{}）\n",
                    piece(item, "/now_record/opponent_clan/tag"),
                    result
                ));
            }

            // 第四行：本行的「登记」按钮，预输入「部落对战#自己标签」。
            // 用正文文字链而非底部 keyboard——按钮只能堆在消息最底部，
            // 20 个部落各一个登记按钮会扎成一团，文字链能落在每行末尾。
            let register = Self::register_link(item, is_group);
            if !register.is_empty() {
                out.push_str(&format!("{register}\n"));
            }
        }

        if total_pages > 1 {
            out.push_str(&format!("\n\n第 {current} / {total_pages} 页"));
            if current > 1 {
                out.push_str(&format!(
                    "　{}",
                    cmd_link(&format!("{page_cmd_prefix}#{}", current - 1), "上一页", is_group)
                ));
            }
            if current < total_pages {
                out.push_str(&format!(
                    "　{}",
                    cmd_link(&format!("{page_cmd_prefix}#{}", current + 1), "下一页", is_group)
                ));
            }
        }

        // 底部说明：告诉用户标签本身可点，以及登记链要补对手标签
        out.push_str("\n\n点击标签查询部落");
        out.push_str("\n点「登记」后请补上对手标签再发送");

        out
    }

    /// 某行部落的标签文字链：标签文字本身可点，点击发 `查询部落#标签`。
    /// 标签为空时不生成（避免无效指令）。
    fn tag_link(item: &Value, is_group: bool) -> String {
        let tag = piece(item, "/tag").trim_start_matches('#').to_string();
        if tag.is_empty() {
            String::new()
        } else {
            // show 是用户在消息里看到的可点击文字，这里就是部落标签本身
            cmd_link(&format!("查询部落#{tag}"), &format!("#{tag}"), is_group)
        }
    }

    /// 某行部落的「登记」文字链：点击预输入 `部落对战#自己标签`，
    /// 用户补上对手标签即可登记本轮对战。对手由用户填，标签只带自己的。
    /// 标签为空时不生成（避免发出「部落对战#」这种无效指令）。
    fn register_link(item: &Value, is_group: bool) -> String {
        let tag = piece(item, "/tag")
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_string();
        if tag.is_empty() {
            String::new()
        } else {
            cmd_link(&format!("部落对战#{tag}"), "登记", is_group)
        }
    }
}

/// 「我的身份」两种抬头：查自己的写「身份号：xxxx」，按身份号查的写「xxxx的部落」。
#[derive(Debug, Clone, PartialEq)]
enum MeTitle {
    Mine,
    Of(String),
}

/// 这条消息是不是「不存在的指令」。
///
/// 判定依据：解析结果是 `Unknown`，即没有命中任何一条已实现的指令。
/// 这类消息一律不回复，也不去后端换登录态——避免群里的闲聊把机器人叫醒，
/// 也避免 `AUTO_CREATE_ACCOUNT=1` 时给无关消息建号。
fn is_absent_command(command: &Command) -> bool {
    matches!(command, Command::Unknown)
}

/// 把 `[1,2,3]` 渲染成 `[1, 2, 3]`，与旧 Python `str(list)` 的观感一致
fn render_power_list(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::Array(items)) => {
            let joined = items
                .iter()
                .map(|item| match item {
                    Value::Number(number) => number.to_string(),
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{joined}]")
        }
        Some(other) => other.to_string(),
        None => "[]".to_string(),
    }
}

/// 从 `2025/01/01 21:00:00` 里取小时
fn hour_of(starts_at: &str) -> u32 {
    starts_at
        .chars()
        .skip(11)
        .take(2)
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// 构造一个指向不可达地址的 Handler：
    /// 只要真去调后端，就一定会拿到错误回复。
    fn handler_touching_unreachable_backend() -> Handler {
        Handler::new(
            Api::new("test-app", "test-secret"),
            Backend::new("http://127.0.0.1:1", "test-key", 5),
            Arc::new(Config {
                qq_app_id: "test-app".into(),
                qq_app_secret: "test-secret".into(),
                qq_intents: 0,
                backend_base: "http://127.0.0.1:1".into(),
                bot_key: "test-key".into(),
                backend_timeout_secs: 5,
                allowed_qq: Vec::new(),
                test_tag: None,
                max_concurrency: 1,
                web_login_url: "https://www.orgvoid.top/om".into(),
            }),
        )
    }

    /// 极简假后端：只认机器人会用到的三个 GET 路径，其余返回业务失败。
    ///
    /// 用来验证「一条消息里的多条指令会被逐条查询、逐条回复」——
    /// 不可达后端只能证明"发过请求"，证明不了"回了对应内容的两条消息"。
    async fn spawn_fake_backend() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let session_calls = Arc::new(AtomicUsize::new(0));
        let clan_calls = Arc::new(AtomicUsize::new(0));
        let session_calls_task = session_calls.clone();
        let clan_calls_task = clan_calls.clone();

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let session_calls = session_calls_task.clone();
                let clan_calls = clan_calls_task.clone();
                tokio::spawn(async move {
                    // 读到请求头结束，再按 Content-Length 读完 body
                    // （登记是 POST form，参数在 body 里，不能只读头）
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    loop {
                        let Ok(n) = socket.read(&mut chunk).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let head_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let content_len = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + content_len {
                        let Ok(n) = socket.read(&mut chunk).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
                    let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));

                    let data = match path {
                        // 登录态：给一个可用 token
                        "/bot/session" => {
                            session_calls.fetch_add(1, Ordering::SeqCst);
                            json!({
                                "created": false,
                                "account_id": 42,
                                "token": "test-token",
                            })
                        }
                        // 查部落：把请求里的标签原样回显，测试据此分辨是哪一条指令的结果
                        "/bot/clan" => {
                            clan_calls.fetch_add(1, Ordering::SeqCst);
                            let tag = query_value(query, "tag");
                            json!({
                                "tag": tag,
                                "name": format!("部落{tag}"),
                                "score": 0,
                                "partner_score": -1,
                                "union": "橘盟互刷",
                                "state": "正常",
                                "create_time": "2024-01-01",
                                "openid_set": [],
                            })
                        }
                        // 登记（POST form）：把收到的参数原样回显，测试据此断言
                        // 「部落对战#我方#对手」里的对手标签确实传到了后端
                        "/record" => {
                            let opponent_tag = query_value(&body, "opponent_tag");
                            json!({
                                "tag": query_value(&body, "tag"),
                                "my_clan_name": "我方部落",
                                "opponent_clan": {
                                    "tag": opponent_tag,
                                    "name": "对手部落",
                                    "union": "测试盟"
                                },
                                "result": "胜",
                                "time": 1,
                                "state": "本盟匹配",
                            })
                        }
                        // 身份列表
                        "/bot/login-code" => json!({
                            "code": "123456",
                            "expires_in_minutes": 5,
                        }),
                        "/qq/one" => json!({
                            "openid": {
                                "id": 42,
                                "user": [{
                                    "name": "海王星",
                                    "tag": "#200RGYQ",
                                    "state": "正常",
                                    "union": "黑白不战",
                                    "now_record": null,
                                }]
                            }
                        }),
                        _ => json!({ "msg": "不支持的路径" }),
                    };

                    let body = json!({ "code": true, "data": data }).to_string();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                });
            }
        });

        (format!("http://{addr}"), session_calls, clan_calls)
    }

    /// 从 query string 里取一个值并做百分号解码（reqwest 会把 `#` 编码成 `%23`）
    fn query_value(query: &str, key: &str) -> String {
        let raw = query
            .split('&')
            .find_map(|pair| {
                pair.split_once('=')
                    .filter(|(k, _)| *k == key)
                    .map(|(_, v)| v)
            })
            .unwrap_or("");
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' && index + 2 < bytes.len() {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    index += 3;
                    continue;
                }
            }
            out.push(bytes[index]);
            index += 1;
        }
        String::from_utf8_lossy(&out).to_string()
    }

    fn handler_for_base(base: &str) -> Handler {
        Handler::new(
            Api::new("test-app", "test-secret"),
            Backend::new(base.to_string(), "test-key", 5),
            Arc::new(Config {
                qq_app_id: "test-app".into(),
                qq_app_secret: "test-secret".into(),
                qq_intents: 0,
                backend_base: base.to_string(),
                bot_key: "test-key".into(),
                backend_timeout_secs: 5,
                allowed_qq: Vec::new(),
                test_tag: None,
                max_concurrency: 1,
                web_login_url: "https://www.orgvoid.top/om".into(),
            }),
        )
    }

    fn message(content: &str) -> IncomingMessage {
        IncomingMessage {
            chat: Chat::C2c {
                open_id: "u1".into(),
            },
            msg_id: "m1".into(),
            qq: "u1".into(),
            content: content.into(),
        }
    }

    fn group_message(content: &str) -> IncomingMessage {
        IncomingMessage {
            chat: Chat::Group {
                open_id: "g1".into(),
            },
            msg_id: "m1".into(),
            qq: "u1".into(),
            content: content.into(),
        }
    }

    /// 开战时间只能私聊取：群里发只回「改私聊」提示，且不去后端取数据。
    /// 后端指向不可达地址——若真去查了，会多出一条错误回复。
    #[tokio::test]
    async fn battle_time_in_group_is_private_only_hint() {
        let handler = handler_touching_unreachable_backend();
        let replies = handler.handle(&group_message("开战时间")).await;
        assert_eq!(
            replies.len(),
            1,
            "群里发开战时间只应回一条提示，不该再去后端取数据：{replies:?}"
        );
        let text = replies[0].render(false).unwrap_or_default();
        assert!(
            text.contains("私聊") && text.contains("开战时间"),
            "提示应引导私聊发开战时间，实际：{text}"
        );
        assert!(
            !text.contains("比大小") && !text.contains("轮数"),
            "群聊提示绝不能吐出开战信息：{text}"
        );
    }

    /// 不存在的指令：不回复，也不去后端换登录态。
    /// 用不可达的后端地址证明——若真去调了后端，必然会拿到一条错误回复。
    #[tokio::test]
    async fn absent_command_is_silent_and_skips_backend() {
        let handler = handler_touching_unreachable_backend();

        for content in ["你好", "在吗", "开始考试", "我选2", "绑定小程序#abc"] {
            let replies = handler.handle(&message(content)).await;
            assert!(
                replies.is_empty(),
                "不存在的指令「{content}」不该有回复，却回了 {replies:?}"
            );
        }
    }

    /// 对照组：存在的指令确实会去后端（这里后端不可达，故会拿到一条错误回复）。
    /// 说明上面的「静默」是拦在登录态查询之前，而不是恰好没报错。
    #[tokio::test]
    async fn existing_command_still_reaches_backend() {
        let handler = handler_touching_unreachable_backend();
        let replies = handler.handle(&message("我的身份")).await;
        assert!(
            !replies.is_empty(),
            "存在的指令应走到后端，不该被当成不存在的指令拦掉"
        );
    }

    /// 部落名独占一行完整显示；第二行只放纯值，不带任何字段名，也不截断
    #[test]
    fn me_entry_keeps_full_name_and_has_no_keys_on_second_line() {
        let long_name = "(被盗拉黑)九游 9011_搁浅倾城 互刷";
        let data = json!({
            "openid": {
                "id": 5525,
                "user": [{
                    "name": long_name,
                    "tag": "#8VYJ08JR",
                    "state": "正常",
                    "union": "橘盟互刷",
                    "now_record": null
                }]
            }
        });

        let out = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert_eq!(out.lines().next().unwrap(), "## 身份号：5525");
        assert!(out.contains(long_name), "部落名被省略或截断");
        assert!(
            out.contains(&format!("**{long_name}**")),
            "部落名未独占整行"
        );
        // 旧的「查询」文字链已去掉：标签本身才是可点的
        assert!(!out.contains("show=\"查询\""), "不该再有「查询」文字链");
        // 部落标签本身是可点击文字链（点击发「查询部落#标签」）
        assert!(out.contains("show=\"#8VYJ08JR\""), "标签本身应为可点文字链");
        assert!(
            out.contains("qqbot-cmd-input"),
            "单聊应该用直接发送的 cmd-input"
        );
        assert!(out.contains("text=\"查询部落%238VYJ08JR\""), "查询指令未正确 urlencode");

        let lines: Vec<&str> = out.lines().collect();
        let name_idx = lines.iter().position(|line| line.contains(long_name)).unwrap();
        // 标签在第二行，后面跟状态与联盟；# 在 show 属性内，不会被当成标题
        assert_eq!(
            lines[name_idx + 1],
            "<qqbot-cmd-input text=\"查询部落%238VYJ08JR\" show=\"#8VYJ08JR\" /> | 正常 | 橘盟互刷"
        );
        assert!(!out.contains("标签："), "第二行出现了字段名");
        assert!(!out.contains("状态："), "第二行出现了字段名");
        assert!(!out.contains("联盟："), "第二行出现了字段名");
        // 底部说明
        assert!(out.contains("点击标签查询部落"), "底部缺少点击说明");
        assert!(
            out.contains("补上对手标签"),
            "底部缺少『登记后补对手标签』提示"
        );
    }

    /// 每条部落数据的第四行是「登记」文字链，预输入「部落对战#自己标签」。
    /// 关键约束：不能扎堆到底部 keyboard——每条各自带自己的标签，用正文链落在行内。
    #[test]
    fn me_entry_has_register_link_with_own_tag() {
        let data = json!({
            "openid": {
                "id": 42,
                "user": [
                    {
                        "name": "部落甲",
                        "tag": "#AAA111",
                        "state": "正常",
                        "union": "橘盟互刷",
                        "now_record": {
                            "state": "本盟匹配",
                            "result": "胜",
                            "opponent_clan": { "tag": "#ZZZ999" }
                        }
                    },
                    {
                        "name": "部落乙",
                        "tag": "#BBB222",
                        "state": "正常",
                        "union": "互刷Z盟",
                        "now_record": null
                    }
                ]
            }
        });

        // 单聊：cmd-input，指令里的 # 编码成 %23
        let out = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert_eq!(
            out.matches("show=\"登记\"").count(),
            2,
            "每条部落各一个登记链，不扎堆"
        );
        assert!(
            out.contains("text=\"部落对战%23AAA111\" show=\"登记\""),
            "第一条登记链应预输入自己的标签"
        );
        assert!(
            out.contains("text=\"部落对战%23BBB222\" show=\"登记\""),
            "第二条登记链应预输入自己的标签（不是第一条的）"
        );
        assert!(
            !out.contains("部落对战%23ZZZ999"),
            "不该用对手标签当登记标签"
        );

        // 第四行：部落名 → 标签行 → 对战信息 → 登记（有 now_record 的条）
        let lines: Vec<&str> = out.lines().collect();
        let name_idx = lines
            .iter()
            .position(|line| line.contains("部落甲"))
            .unwrap();
        assert!(lines[name_idx + 1].contains("show=\"#AAA111\""));
        assert!(lines[name_idx + 2].contains("本轮对战"));
        assert!(
            lines[name_idx + 3].contains("show=\"登记\""),
            "登记应在对战信息之后独占一行：{}",
            lines[name_idx + 3]
        );

        // 无 now_record 的条：部落名 → 标签行 → 登记（第三行）
        let name2_idx = lines
            .iter()
            .position(|line| line.contains("部落乙"))
            .unwrap();
        assert!(
            lines[name2_idx + 2].contains("show=\"登记\""),
            "无对战记录的条登记紧跟标签行"
        );

        // 点击后发出的指令要能被解析成登记，标签就是自己的、对手留空
        assert_eq!(
            crate::command::parse("部落对战#AAA111"),
            Command::Register {
                tag: "#AAA111".into(),
                opponent: None
            }
        );

        // 群聊：改 cmd-input（点击填入输入框，用户再补对手标签）
        let group = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", true);
        assert_eq!(
            group.matches("show=\"登记\"").count(),
            2,
            "群聊也是每条各一个登记链"
        );
        assert!(
            group.contains("<qqbot-cmd-input text=\"部落对战%23AAA111\" show=\"登记\" />"),
            "群聊登记链应为 cmd-input（点击填入输入框）"
        );
        assert!(
            group.contains("<qqbot-cmd-input text=\"部落对战%23BBB222\" show=\"登记\" />"),
            "群聊第二条也应带自己的标签"
        );
    }

    /// 标签为空的部落不生成登记链——避免发出「部落对战#」这种无效指令。
    #[test]
    fn me_entry_without_tag_has_no_register_link() {
        let data = json!({
            "openid": {
                "id": 42,
                "user": [{ "name": "无标签部落", "tag": "", "state": "正常", "union": "" }]
            }
        });
        let out = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert!(!out.contains("show=\"登记\""), "空标签不该生成登记链");
        assert!(!out.contains("部落对战"), "空标签不该出现登记指令");
    }

    /// 「查询身份#身份号」走的是 /qq/one?id=，返回结构与「我的身份」相同，
    /// 部落行排版复用 render_me，但抬头与「我的身份」不同。
    #[test]
    fn identity_query_reuses_me_layout() {
        let data = json!({
            "openid": {
                "id": 1042,
                "user": [{
                    "name": "海王星",
                    "tag": "#200RGYQ",
                    "state": "正常",
                    "union": "黑白不战",
                    "now_record": null
                }]
            }
        });
        let out = Handler::render_me(
            &data,
            MeTitle::Of("1042".into()),
            None,
            "查询身份#1042",
            false,
        );
        // 「查询身份号」抬头是「xxxx的部落」；「我的身份」抬头则是「身份号：xxxx」
        assert_eq!(out.lines().next().unwrap(), "## 1042的部落");
        assert!(!out.contains("我的身份"), "抬头不应再写「我的身份」");
        assert!(!out.contains("**身份号**"), "身份号那行应已删除");
        assert!(out.contains("**海王星**"), "部落名未独占整行");
        assert!(out.contains(
            "<qqbot-cmd-input text=\"查询部落%23200RGYQ\" show=\"#200RGYQ\" /> | 正常 | 黑白不战"
        ));
        assert!(!out.contains("标签：") && !out.contains("状态：") && !out.contains("联盟："));
        // 每行一个标签文字链（不是底部按钮），指令正确编码
        assert_eq!(
            out.matches("show=\"#200RGYQ\"").count(),
            1,
            "应有 1 个标签文字链"
        );
        assert!(!out.contains("show=\"查询\""), "不该再有「查询」文字链");
        // 解析出的指令确实携带这个身份号
        assert_eq!(
            crate::command::parse("查询身份#1042"),
            Command::QueryIdentity {
                id: "1042".into(),
                page: None
            }
        );
    }

    /// 两条指令抬头必须区分：我的身份 = 身份号：xxxx；查询身份号 = xxxx的部落
    #[test]
    fn me_titles_differ_between_self_and_query() {
        let data = json!({
            "openid": {
                "id": 1042,
                "user": [{ "name": "海王星", "tag": "#200RGYQ", "state": "正常", "union": "黑白不战" }]
            }
        });
        let mine = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert_eq!(mine.lines().next().unwrap(), "## 身份号：1042");
        let query = Handler::render_me(
            &data,
            MeTitle::Of("1042".into()),
            None,
            "查询身份#1042",
            false,
        );
        assert_eq!(query.lines().next().unwrap(), "## 1042的部落");
    }

    /// 超过每页 20 个部落时分页：正文只出当前页，查询链接随行、翻页用正文文字链
    #[test]
    fn identity_list_paginates_buttons_and_content() {
        let users: Vec<Value> = (1..=25)
            .map(|i| {
                json!({
                    "name": format!("部落{i}"),
                    "tag": format!("#TAG{i:03}"),
                    "state": "正常",
                    "union": "橘盟互刷"
                })
            })
            .collect();
        let data = json!({ "openid": { "id": 1042, "user": users } });

        // 第一页：20 行部落各带标签文字链 + 下一页文字链
        let p1 = Handler::render_me(&data, MeTitle::Of("1042".into()), None, "查询身份#1042", false);
        assert!(p1.contains("**部落1**"));
        assert!(!p1.contains("**部落21**"), "第一页不该出现第 21 个部落");
        assert!(p1.contains("第 1 / 2 页"));
        assert_eq!(p1.matches("show=\"#TAG").count(), 20, "每行一个标签文字链");
        assert!(p1.contains("show=\"#TAG001\""));
        assert!(p1.contains("show=\"#TAG020\""));
        assert!(p1.contains("text=\"查询部落%23TAG001\""));
        assert!(p1.contains("text=\"查询部落%23TAG020\""));
        assert!(p1.contains("show=\"下一页\""));
        assert!(p1.contains("text=\"查询身份%231042%232\""));
        // 翻页文字链点出来的指令必须能被解析
        assert_eq!(
            crate::command::parse("查询身份#1042#2"),
            Command::QueryIdentity { id: "1042".into(), page: Some(2) }
        );

        // 第二页：5 行 + 上一页文字链
        let p2 = Handler::render_me(&data, MeTitle::Mine, Some(2), "我的身份", false);
        assert!(p2.contains("**部落25**"));
        assert!(!p2.contains("**部落1**"), "第二页不该出现第 1 个部落");
        assert!(p2.contains("第 2 / 2 页"));
        assert_eq!(p2.matches("show=\"#TAG").count(), 5);
        assert!(p2.contains("show=\"上一页\""));
        assert!(p2.contains("text=\"我的身份%231\""));
        assert_eq!(crate::command::parse("我的身份#1"), Command::Me { page: Some(1) });

        // 单页时不出现翻页链
        let one = json!({ "openid": { "id": 1042, "user": [
            { "name": "A", "tag": "#A", "state": "正常", "union": "x" }
        ] } });
        let p3 = Handler::render_me(&one, MeTitle::Mine, None, "我的身份", false);
        assert!(!p3.contains("show=\"上一页\"") && !p3.contains("show=\"下一页\""));
        assert_eq!(p3.matches("show=\"#A\"").count(), 1);
        // 底部说明每条都有
        assert!(p3.contains("点击标签查询部落"));
    }

    /// 单聊/群聊统一用 cmd-input（enter 不支持 show）
    #[test]
    fn identity_links_use_cmd_input_in_group() {
        let data = json!({
            "openid": {
                "id": 1042,
                "user": [{ "name": "海王星", "tag": "#200RGYQ", "state": "正常", "union": "黑白不战" }]
            }
        });
        let single = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert!(single.contains("qqbot-cmd-input"));
        let group = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", true);
        assert!(group.contains("qqbot-cmd-input"));
    }

    /// 标签文字链点出来的指令必须能被解析成「查询部落#标签」
    #[test]
    fn tag_link_dispatches_to_clan_query() {
        let data = json!({
            "openid": {
                "id": 1042,
                "user": [{ "name": "海王星", "tag": "#200RGYQ", "state": "正常", "union": "黑白不战" }]
            }
        });
        let out = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert_eq!(
            crate::command::parse("查询部落#200RGYQ"),
            Command::ClanInfo {
                tag: "#200RGYQ".into()
            }
        );
        // 正文里那一条链接的文字链，编码后与解析用的指令一致
        assert!(out.contains("text=\"查询部落%23200RGYQ\""));
    }

    /// 没有绑定部落时不给点击说明（没有标签可点）
    #[test]
    fn empty_identity_has_no_click_hint() {
        let data = json!({ "openid": { "id": 1042, "user": [] } });
        let out = Handler::render_me(&data, MeTitle::Mine, None, "我的身份", false);
        assert!(out.contains("该身份号没有绑定部落"));
        assert!(
            !out.contains("点击标签查询部落"),
            "没有标签可点时不该有说明"
        );
    }

    /// 部落信息里的身份号本身是可点的，点击发「查询身份#身份号」
    #[test]
    fn clan_identity_links_to_identity_query() {
        let data = json!({
            "tag": "#200RGYQ",
            "name": "海王星",
            "score": 0,
            "partner_score": -1,
            "union": "黑白不战",
            "state": "正常",
            "create_time": "2023-04-12",
            "openid_set": [{ "id": 1042, "name": "0盟 1042 伊甸园" }]
        });
        let out = handler_touching_unreachable_backend().render_clan(&data, false);
        // 身份号是文字链，不是纯文本
        assert!(
            out.contains("<qqbot-cmd-input text=\"查询身份%231042\" show=\"1042\" />"),
            "身份号应为可点文字链，实际：{out}"
        );
        // 点击后发出的指令必须能被解析成「查询身份」
        assert_eq!(
            crate::command::parse("查询身份#1042"),
            Command::QueryIdentity {
                id: "1042".into(),
                page: None
            }
        );
        // 其余字段不受影响
        assert!(out.contains("**部落标签**：#200RGYQ"));
        assert!(out.contains("**部落名字**：海王星"));
    }

    /// 一个部落绑了多个身份号时，每个都是独立可点的链接
    #[test]
    fn clan_with_multiple_identities_links_each() {
        let data = json!({
            "tag": "#ABC",
            "name": "多身份",
            "openid_set": [{ "id": 1042 }, { "id": 1053 }]
        });
        let out = handler_touching_unreachable_backend().render_clan(&data, false);
        assert!(out.contains("show=\"1042\""));
        assert!(out.contains("show=\"1053\""));
        assert_eq!(
            out.matches("qqbot-cmd-input").count(),
            2,
            "两个身份号各一个链接"
        );
    }

    /// 没有绑定身份号时写「未绑定」，不产生链接
    #[test]
    fn clan_without_identity_has_no_link() {
        let data = json!({ "tag": "#ABC", "name": "无主", "openid_set": [] });
        let out = handler_touching_unreachable_backend().render_clan(&data, false);
        assert!(out.contains("**身份号**：未绑定"));
        assert!(!out.contains("qqbot-cmd-input"), "没有身份号就不该有链接");

        let missing = json!({ "tag": "#ABC", "name": "无主" });
        let out2 = handler_touching_unreachable_backend().render_clan(&missing, false);
        assert!(out2.contains("**身份号**：未绑定"));
    }

    /// 群聊里身份号链接要用 cmd-input（enter 仅单聊可用）
    #[test]
    fn clan_identity_link_uses_cmd_input_in_group() {
        let data = json!({ "tag": "#ABC", "name": "X", "openid_set": [{ "id": 1042 }] });
        let group = handler_touching_unreachable_backend().render_clan(&data, true);
        assert!(group.contains("qqbot-cmd-input"));
    }

    /// 按钮点出来的指令必须能被解析成「查询部落」，标签由 parse 补 #
    #[test]
    fn register_buttons_dispatch_to_clan_query() {
        let data = json!({
            "tag": "#ABC",
            "opponent_clan": { "tag": "#DEF" }
        });
        let buttons = Handler::register_buttons(&data);
        assert_eq!(buttons.len(), 2);
        assert_eq!(buttons[0].label, "查我方部落");
        assert_eq!(buttons[1].label, "查对方部落");
        assert!(matches!(
            command::parse(&buttons[0].command),
            Command::ClanInfo { tag } if tag == "#ABC"
        ));
        assert!(matches!(
            command::parse(&buttons[1].command),
            Command::ClanInfo { tag } if tag == "#DEF"
        ));

        // 没有对手时只挂我方按钮，不生成空指令
        let no_opponent = json!({ "tag": "#ABC", "opponent_clan": { "tag": "" } });
        assert_eq!(Handler::register_buttons(&no_opponent).len(), 1);
    }

    /// 查询部落回复底部挂 4 个「修改部落状态」按钮，点出来的是合法 SetState 指令
    #[test]
    fn clan_state_buttons_dispatch_to_set_state() {
        let data = json!({ "tag": "#ABC", "name": "测试部落" });
        let buttons = Handler::clan_state_buttons(&data);

        assert_eq!(buttons.len(), 4, "应有正常/冻结/寄生虫/未加盟四个按钮");
        let expected = [
            ("正常", "0"),
            ("冻结", "1"),
            ("寄生虫", "2"),
            ("未加盟", "3"),
        ];
        for (button, (label, code)) in buttons.iter().zip(expected.iter()) {
            assert_eq!(button.label, *label);
            assert_eq!(button.command, format!("部落状态#ABC#{code}"));
            // 按钮点出来的指令必须能解析成「修改状态」，标签补 #、状态编号不丢
            assert_eq!(
                command::parse(&button.command),
                Command::SetState {
                    tag: "#ABC".into(),
                    state: (*code).into(),
                },
                "按钮指令解析错误：{}",
                button.command
            );
        }
    }

    /// 标签为空时不生成按钮，避免发出「部落状态##1」这种无效指令
    #[test]
    fn clan_state_buttons_skip_empty_tag() {
        for tag in ["", "#"] {
            let data = json!({ "tag": tag, "name": "X" });
            assert!(
                Handler::clan_state_buttons(&data).is_empty(),
                "标签为 {tag:?} 时不该生成按钮"
            );
        }
        // 带空格的标签应被清理
        let spaced = json!({ "tag": "  #ABC  ", "name": "X" });
        let buttons = Handler::clan_state_buttons(&spaced);
        assert_eq!(buttons.len(), 4);
        assert_eq!(buttons[0].command, "部落状态#ABC#0");
    }

    /// 端到端：查部落这条指令的回复确实带着 4 个状态按钮（挂在中控 bot 的 keyboard 上）
    #[tokio::test]
    async fn clan_query_reply_carries_state_buttons() {
        let (base, _session_calls, _clan_calls) = spawn_fake_backend().await;
        let handler = handler_for_base(&base);

        let replies = handler.handle(&message("查询部落#ABC")).await;
        assert_eq!(replies.len(), 1);
        let keyboard = replies[0].keyboard(false).expect("查部落回复应带按钮");
        let rows = keyboard["content"]["rows"].as_array().unwrap();
        let buttons: Vec<Value> = rows
            .iter()
            .flat_map(|r| r["buttons"].as_array().unwrap().clone())
            .collect();
        assert_eq!(buttons.len(), 4, "4 个状态按钮");
        assert_eq!(rows.len(), 1, "每排 5 个，4 个一排放下");
        assert_eq!(buttons[0]["action"]["data"], "部落状态#ABC#0");
        assert_eq!(buttons[1]["action"]["data"], "部落状态#ABC#1");
        assert_eq!(buttons[2]["action"]["data"], "部落状态#ABC#2");
        assert_eq!(buttons[3]["action"]["data"], "部落状态#ABC#3");
    }

    /// 一条消息里连点两个标签（QQ 会用空格拼成一条消息）：
    /// 必须切成两条指令、查两次、回两条消息——而不是揉成一条乱码指令。
    #[tokio::test]
    async fn multiple_commands_in_one_message_produce_separate_replies() {
        let (base, _session_calls, clan_calls) = spawn_fake_backend().await;
        let handler = handler_for_base(&base);

        let replies = handler.handle(&message("查询部落#ABC 查询部落#DEF")).await;

        // 两条指令 → 两条回复
        assert_eq!(
            replies.len(),
            2,
            "两条指令应回两条消息，实际 {:?}",
            replies.len()
        );
        // 后端被查了两次（不是一次）
        assert_eq!(
            clan_calls.load(Ordering::SeqCst),
            2,
            "两条指令应各自查一次后端"
        );

        // 每条回复的内容对得上自己的标签，没有串味
        let bodies: Vec<String> = replies
            .iter()
            .map(|reply| reply.render(false).unwrap_or_default())
            .collect();
        assert!(
            bodies[0].contains("#ABC") && bodies[0].contains("部落#ABC"),
            "第一条回复应是 #ABC 的部落信息，实际：{}",
            bodies[0]
        );
        assert!(
            bodies[1].contains("#DEF") && bodies[1].contains("部落#DEF"),
            "第二条回复应是 #DEF 的部落信息，实际：{}",
            bodies[1]
        );
        assert!(
            !bodies[0].contains("#DEF") && !bodies[1].contains("#ABC"),
            "两条回复的内容串了：{bodies:?}"
        );
    }

    /// 夹在中间的闲聊不该把同一条消息里的有效指令一起吞掉
    #[tokio::test]
    async fn unknown_segment_does_not_sink_valid_commands() {
        let (base, _session_calls, clan_calls) = spawn_fake_backend().await;
        let handler = handler_for_base(&base);

        let replies = handler.handle(&message("你好 查询部落#ABC")).await;

        assert_eq!(replies.len(), 1, "闲聊不该产生回复，有效指令仍要回");
        assert_eq!(clan_calls.load(Ordering::SeqCst), 1);
        assert!(replies[0]
            .render(false)
            .unwrap_or_default()
            .contains("#ABC"));
    }

    /// 多条指令共用一次登录态：查两次部落也只换一次 token
    #[tokio::test]
    async fn login_state_is_fetched_once_for_multiple_commands() {
        let (base, session_calls, _clan_calls) = spawn_fake_backend().await;
        let handler = handler_for_base(&base);

        let replies = handler
            .handle(&message("我的身份 我的身份 查询身份#42"))
            .await;

        assert_eq!(replies.len(), 3, "三条指令应回三条消息");
        assert_eq!(
            session_calls.load(Ordering::SeqCst),
            1,
            "登录态只应换一次，多条指令共用"
        );
    }

    /// 端到端：预输入的登记指令后面带空格 + 对手标签
    /// （「部落对战#xxx #qwerty」），对手标签必须完整传到后端，
    /// 不能被 parse_all 当成段尾杂字砍掉——否则登记的是本盟匹配，直接错位。
    #[tokio::test]
    async fn register_with_spaced_opponent_reaches_backend() {
        let (base, _session_calls, _clan_calls) = spawn_fake_backend().await;
        let handler = handler_for_base(&base);

        let replies = handler.handle(&message("部落对战#ABC #DEF")).await;
        assert_eq!(replies.len(), 1, "登记应回一条消息");
        let text = replies[0].render(false).unwrap_or_default();
        // 假后端把收到的 opponent_tag 回显在「对手标签」行里；
        // 若 #DEF 被截断，这里会是空或后端默认值，测试即失败。
        assert!(
            text.contains("**对手标签**：#DEF"),
            "对手标签应完整传到后端，实际回复：{text}"
        );
        assert!(
            text.contains("**我方标签**：#ABC"),
            "我方标签不应被对手污染：{text}"
        );
    }

    /// 主菜单：4 个无参按钮直接发送、2×2 排布；正文只给管理/成员两条说明
    #[test]
    fn main_menu_is_four_direct_buttons_in_two_by_two() {
        let replies = handler_touching_unreachable_backend().menu();
        assert_eq!(replies.len(), 1, "主菜单应回一条 markdown");
        let reply = &replies[0];

        let content = reply.render(false).expect("主菜单不应该是图片");
        assert!(
            content.contains("## 指令菜单"),
            "主菜单正文应有 markdown 标题"
        );

        let kb = reply.keyboard(false).expect("主菜单应带 4 个按钮");
        let rows = kb["content"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "4 个按钮应排成 2 排");
        for row in rows {
            assert_eq!(
                row["buttons"].as_array().unwrap().len(),
                2,
                "每排 2 个（2×2）"
            );
        }
        let buttons: Vec<&Value> = rows
            .iter()
            .flat_map(|row| row["buttons"].as_array().unwrap())
            .collect();
        assert_eq!(buttons.len(), 4, "主菜单共 4 个按钮");
        let expected = [
            ("管理指令", "管理指令"),
            ("成员指令", "成员指令"),
            ("网站登录", "登录"),
            ("我的身份", "我的身份"),
        ];
        for (button, (label, cmd)) in buttons.iter().zip(expected.iter()) {
            assert_eq!(button["render_data"]["label"], *label, "按钮文字错位");
            assert_eq!(button["action"]["data"], *cmd, "按钮指令应是裸指令");
            // 4 个都是无参指令，单聊点击应直接发送
            assert!(
                button["action"].get("enter") == Some(&serde_json::json!(true)),
                "无参按钮「{label}」应直接发送"
            );
        }
        // 正文只给管理指令、成员指令写说明；辅助类的说明是多余的
        assert!(content.contains("管理指令 — 改动数据"), "缺管理指令说明");
        assert!(content.contains("成员指令 — 登记"), "缺成员指令说明");
        assert!(!content.contains("1. 管理指令"), "主菜单不该有数字编号");
        assert!(
            !content.contains("私聊获取网站登录码"),
            "辅助类说明多余，不该写"
        );
        assert!(
            !content.contains("查绑定身份与名下部落"),
            "辅助类说明多余，不该写"
        );
    }

    /// 二级菜单：管理/成员各自列出本类文字链 + 说明，且都不含辅助类
    #[test]
    fn submenus_list_only_their_own_commands() {
        let handler = handler_touching_unreachable_backend();

        let admin = handler.admin_menu();
        let admin_content = admin[0].render(false).unwrap();
        assert!(admin[0].keyboard(false).is_none(), "二级菜单不该有底部按钮");
        for (name, cmd, desc) in command::ADMIN_COMMANDS {
            assert!(
                admin_content.contains(&cmd_link(cmd, name, false)),
                "管理菜单缺「{name}」文字链"
            );
            assert!(
                admin_content.lines().any(|l| l == *desc),
                "管理菜单缺「{name}」说明独占一行"
            );
        }
        assert!(
            !admin_content.contains(&cmd_link("登录", "登录", false)),
            "辅助类不该进管理菜单"
        );
        assert!(
            !admin_content.contains(&cmd_link("部落对战", "部落对战", false)),
            "登记属于成员类"
        );

        let member = handler.member_menu();
        let member_content = member[0].render(false).unwrap();
        assert!(
            member[0].keyboard(false).is_none(),
            "二级菜单不该有底部按钮"
        );
        for (name, cmd, desc) in command::MEMBER_COMMANDS {
            assert!(
                member_content.contains(&cmd_link(cmd, name, false)),
                "成员菜单缺「{name}」文字链"
            );
            assert!(
                member_content.lines().any(|l| l == *desc),
                "成员菜单缺「{name}」说明独占一行"
            );
        }
        assert!(
            !member_content.contains(&cmd_link("部落开战", "部落开战", false)),
            "开战属于管理类"
        );
    }

    /// 每条指令参考部落列表的块式排版：指令名独占一行、说明独占一行、
    /// 每条用 `***` 分隔，不带数字编号；不分页、不扎堆。
    #[test]
    fn menu_covers_all_commands_with_descriptions() {
        let handler = handler_touching_unreachable_backend();
        for (title, items) in [
            ("管理指令", command::ADMIN_COMMANDS),
            ("成员指令", command::MEMBER_COMMANDS),
        ] {
            let replies = if title == "管理指令" {
                handler.admin_menu()
            } else {
                handler.member_menu()
            };
            assert_eq!(replies.len(), 1, "{title}应一页列全，不分页");
            let content = replies[0].render(false).unwrap();
            assert!(!content.contains("下一页"), "{title}不该有翻页");
            assert!(
                replies[0].keyboard(false).is_none(),
                "{title}不该有底部按钮"
            );
            let lines: Vec<&str> = content.lines().collect();
            for (name, cmd, desc) in items.iter() {
                // 指令名文字链独占一行，说明独占下一行（块式列表，不写编号）
                let link = cmd_link(cmd, name, false);
                let link_pos = lines
                    .iter()
                    .position(|l| *l == link)
                    .unwrap_or_else(|| panic!("{title}缺「{name}」文字链独占一行"));
                assert_eq!(
                    lines.get(link_pos + 1).copied(),
                    Some(*desc),
                    "{title}「{name}」说明应紧跟在指令名下一行"
                );
                assert!(
                    !content.contains(&format!("1. {link}")),
                    "{title}不该有数字编号"
                );
            }
            // 每条以 *** 分隔，块数应与指令数一致
            assert_eq!(
                content.matches("\n\n***\n\n").count(),
                items.len(),
                "{title}分割线块数应等于指令数"
            );
            assert!(content.trim_end().ends_with("***"), "{title}缺分割线收尾");
        }
    }

    /// 菜单文字链点击后发出的指令都有响应：带参返回用法提示（Invalid），
    /// 无参解析成具体 Command，绝不能落到 Unknown 被静默忽略。
    /// 私聊「登录」回复含网站地址：默认地址与 WEB_LOGIN_URL 自定义地址都生效
    #[tokio::test]
    async fn login_reply_contains_configured_web_url() {
        fn text_of(replies: &[Reply]) -> String {
            replies
                .iter()
                .map(|reply| match reply {
                    Reply::Text { content, .. } => content.as_str(),
                    _ => "",
                })
                .collect::<Vec<_>>()
                .join("\n")
        }

        let (base, _, _) = spawn_fake_backend().await;

        let default_handler = handler_for_base(&base);
        let default_text = text_of(&default_handler.handle(&message("登录")).await);
        assert!(
            default_text.contains("登录码：123456"),
            "应含登录码：{default_text}"
        );
        assert!(
            default_text.contains("https://www.orgvoid.top/om"),
            "默认应含官网地址：{default_text}"
        );

        let custom_handler = Handler::new(
            Api::new("test-app", "test-secret"),
            Backend::new(base.clone(), "test-key", 5),
            Arc::new(Config {
                web_login_url: "https://login.example.com/web".into(),
                ..(*default_handler.config).clone()
            }),
        );
        let custom_text = text_of(&custom_handler.handle(&message("登录")).await);
        assert!(
            custom_text.contains("https://login.example.com/web"),
            "自定义地址应生效：{custom_text}"
        );
        assert!(
            !custom_text.contains("www.orgvoid.top"),
            "自定义后不应再出现默认地址：{custom_text}"
        );
    }

    #[test]
    fn menu_links_all_dispatch_to_a_response() {
        assert_eq!(command::parse("管理指令"), Command::AdminMenu);
        assert_eq!(command::parse("成员指令"), Command::MemberMenu);
        for (group, items) in [
            ("辅助", command::ASSIST_COMMANDS),
            ("管理", command::ADMIN_COMMANDS),
            ("成员", command::MEMBER_COMMANDS),
        ] {
            for (label, cmd, _) in items {
                let parsed = command::parse(cmd);
                // 带 # 的文字链应返回用法提示，其余应解析成具体指令；两者都必须有响应
                assert!(
                    matches!(parsed, Command::Invalid { .. }) || parsed != Command::Unknown,
                    "{group}文字链「{label}」发出的 {cmd} 落到 Unknown，点击会没反应"
                );
            }
        }
    }

    /// 端到端：点主菜单「管理指令」文字链 → 管理菜单 markdown；
    /// 点管理菜单「添加部落」文字链（发「添加部落#」）→ 返回用法提示而非静默。
    #[tokio::test]
    async fn menu_navigation_end_to_end() {
        let handler = handler_touching_unreachable_backend();

        let sub = handler.handle(&message("管理指令")).await;
        assert_eq!(sub.len(), 1, "点管理指令应回一条菜单");
        assert!(sub[0].render(false).unwrap().contains("## 管理指令"));
        assert!(!sub[0].image_bytes().is_some(), "二级菜单也应是 markdown");

        // 点二级菜单里的「添加部落」文字链：发出的是「添加部落#」
        let hint = handler.handle(&message("添加部落#")).await;
        assert_eq!(hint.len(), 1, "点带参文字链应回一条用法提示");
        let text = hint[0].render(false).unwrap_or_default();
        assert!(
            text.contains("指令格式：添加部落"),
            "应返回添加部落的用法提示，实际：{text}"
        );
    }
}
