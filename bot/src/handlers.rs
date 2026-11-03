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
use crate::qq::{Api, IncomingMessage};
use crate::reply::{piece, piece_or, Reply};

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
    pub async fn handle(&self, message: &IncomingMessage) -> Vec<Reply> {
        if !self.config.is_allowed(&message.qq) {
            tracing::info!(qq = %message.qq, "QQ 不在白名单，忽略");
            return Vec::new();
        }

        let command = command::parse(&message.content);

        // 不需要登录态的三类：看菜单、绑定、查部落
        match &command {
            Command::Menu => return self.menu(),
            Command::Bind { account_id, code } => {
                return match self.backend.band(&message.qq, account_id, code).await {
                    Ok(_) => vec![Reply::ok(format!("成功绑定身份号{account_id}\n"))],
                    Err(err) => self.fail(err),
                };
            }
            Command::ClanInfo { tag } => {
                return match self.backend.clan(tag).await {
                    Ok(data) => vec![Reply::ok(self.render_clan(&data))],
                    Err(err) => self.fail(err),
                };
            }
            // 日记只是拼一个图片地址，不需要登录态
            Command::Diary { tag, page } => return self.diary(tag, page.as_deref()),
            Command::ExamUnavailable => {
                return vec![Reply::plain("考试功能未随数据迁移，暂不可用~")];
            }
            _ => {}
        }

        let session = match self.backend.session(&message.qq).await {
            Ok(session) => session,
            Err(err) => return self.fail(err),
        };
        tracing::debug!(
            qq = %message.qq,
            account_id = session.account_id,
            bound = session.bound,
            "解析到发送者身份"
        );

        let Some(token) = self.require_session(&session) else {
            return self.bind_prompt();
        };

        self.execute(&command, &token, &message.qq).await
    }

    fn require_session(&self, session: &Session) -> Option<String> {
        if !session.bound {
            return None;
        }
        session.token.clone()
    }

    fn menu(&self) -> Vec<Reply> {
        match &self.config.menu_image {
            Some(spec) => vec![Reply::image(spec.clone())],
            None => vec![Reply::plain(command::menu_text())],
        }
    }

    fn bind_prompt(&self) -> Vec<Reply> {
        let mut replies = vec![Reply::plain(
            "你还没有绑定小程序，请先在小程序里获取验证码，再发送：绑定小程序#身份号#验证码",
        )];
        if let Some(spec) = &self.config.bind_image {
            replies.push(Reply::image(spec.clone()));
        }
        replies
    }

    /// 对战日记图片：后端不渲染图片，这里把地址模板拼出来（未配置就明说）
    fn diary(&self, tag: &str, page: Option<&str>) -> Vec<Reply> {
        let Some(template) = &self.config.diary_image else {
            return vec![Reply::plain("日记图片服务未配置，请联系管理员~")];
        };
        let url = template
            .replace("{tag}", tag.trim_start_matches('#'))
            .replace("{page}", page.unwrap_or("0"));
        vec![Reply::image(url)]
    }

    fn fail(&self, err: BackendError) -> Vec<Reply> {
        match err {
            BackendError::Biz(msg) => vec![Reply::plain(msg)],
            BackendError::Unauthorized => vec![Reply::plain(
                "身份验证失败，请重新发送【绑定小程序#身份号#验证码】后再试~",
            )],
            BackendError::Unavailable(detail) => {
                tracing::error!(error = %detail, "后端接口不可用");
                vec![Reply::plain("系统繁忙，请稍后再试~")]
            }
        }
    }

    async fn execute(&self, command: &Command, token: &str, qq: &str) -> Vec<Reply> {
        match command {
            Command::Menu
            | Command::Bind { .. }
            | Command::ClanInfo { .. }
            | Command::Diary { .. }
            | Command::ExamUnavailable => Vec::new(),

            Command::Register { tag, opponent } => {
                self.register(token, tag, opponent.as_deref()).await
            }

            Command::Unbind => {
                let data = match self
                    .backend
                    .submit(
                        Method::PUT,
                        "app/band/qqbot",
                        token,
                        &[
                            ("type", "delete".to_string()),
                            ("qq", qq.to_string()),
                        ],
                    )
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::ok(format!(
                    "成功解绑身份号{}\n",
                    piece(&data, "/openid")
                ))]
            }

            Command::Me => {
                let data = match self
                    .backend
                    .get("qq/one", token, &[("qq", qq.to_string())])
                    .await
                {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                vec![Reply::ok(self.render_me(&data))]
            }

            Command::Permissions => {
                let data = match self.backend.get("user/admin/power", token, &[]).await {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let mut out = String::new();
                for item in data.as_array().cloned().unwrap_or_default() {
                    out.push_str(&format!(
                        "{}|{}\n",
                        piece(&item, "/id"),
                        piece(&item, "/name")
                    ));
                }
                vec![Reply::ok(out)]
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!("『{tag}』记录已删除，重新登记即可。\n"))]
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!(
                    "部落标签：{tag}\n积分变动：{}\n",
                    piece(&data, "/score")
                ))]
            }

            Command::OpenBattle => {
                if let Err(err) = self.backend.get("time/lock", token, &[]).await {
                    return self.fail(err);
                }
                vec![Reply::ok("开启新一轮部落战，登记功能已开放~\n")]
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!("『{tag}』更新成功~\n"))]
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
                vec![Reply::ok(format!("『{tag}』逆转输赢成功~\n"))]
            }

            Command::AllTickets => {
                let data = match self.backend.get("sure/win/all", token, &[]).await {
                    Ok(data) => data,
                    Err(err) => return self.fail(err),
                };
                let mut out = String::from("标签|名字|联盟|次数\n");
                for item in data.as_array().cloned().unwrap_or_default() {
                    out.push_str(&format!(
                        "{}|{}|{}|{}\n\n",
                        piece(&item, "/tag__tag"),
                        piece(&item, "/tag__name"),
                        piece(&item, "/tag__union"),
                        piece(&item, "/num")
                    ));
                }
                vec![Reply::ok(out)]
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
                vec![Reply::ok(format!("『{tag}』逆转券添加{num}次成功~\n"))]
            }

            Command::DeleteTicket { id } => {
                if let Err(err) = self
                    .backend
                    .get(&format!("sure/win/{id}"), token, &[])
                    .await
                {
                    return self.fail(err);
                }
                vec![Reply::ok(format!("id为『{id}』删除成功~\n"))]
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
                    return vec![Reply::plain("该部落没有逆转券~")];
                }
                let first = &tickets[0];
                let mut out = format!(
                    "\n部落标签：{}\n部落名字：{}\n部落状态：{}\n部落联盟：{}",
                    piece(first, "/tag/tag"),
                    piece(first, "/tag/name"),
                    piece(first, "/tag/state"),
                    piece(first, "/tag/union")
                );
                out.push_str("\n\n********明细如下********\nid|添加日期|使用日期\n\n");
                for item in &tickets {
                    let used = piece(item, "/time");
                    out.push_str(&format!(
                        "{}|{}|{}\n\n",
                        piece(item, "/id"),
                        piece(item, "/create_time"),
                        if used.is_empty() { "待用".to_string() } else { used }
                    ));
                }
                vec![Reply::ok(out)]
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!(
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
                    return vec![Reply::plain("该联盟无管理")];
                }
                let mut out = format!(
                    "\n所属联盟：{}\n\n********管理如下********\n",
                    piece(&admins[0], "/union")
                );
                for item in &admins {
                    out.push_str(&format!(
                        "{}[{}]{}\n\n",
                        piece(item, "/name"),
                        piece(item, "/openid"),
                        render_power_list(item, "/admin_power")
                    ));
                }
                vec![Reply::ok(out)]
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!(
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
                vec![Reply::ok(format!("{tag}部落转移成功~\n"))]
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
                    Reply::plain("开始平衡积分~"),
                    Reply::ok(format!(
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
                    "人数：50人\n轮数：{}\n时间：{}\n**********比大小**********\nZ盟：{}\n橘盟：{}\n",
                    piece(&data, "/id"),
                    starts_at,
                    if judge { "小" } else { "大" },
                    if judge { "大" } else { "小" }
                );
                if hour_of(&starts_at) < 12 {
                    out.push_str("\nPs:注意时间是早上~\n");
                }
                vec![Reply::ok(out)]
            }

            Command::Invalid { hint } => vec![Reply::plain(*hint)],
            Command::Unknown => vec![Reply::plain("我还不会这个指令，请检查指令~")],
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

        vec![Reply::ok(self.render_register(&data))]
    }

    fn render_register(&self, data: &Value) -> String {
        let state = piece(data, "/state");
        let mut out = String::new();

        out.push_str(&format!("我方标签：{}\n", piece(data, "/tag")));
        out.push_str(&format!("我方名字：{}\n", piece(data, "/my_clan_name")));
        out.push_str(&format!(
            "对手标签：{}\n",
            piece(data, "/opponent_clan/tag")
        ));
        out.push_str(&format!(
            "对手名字：{}\n",
            piece(data, "/opponent_clan/name").replace('.', "。")
        ));
        out.push_str(&format!(
            "对手联盟：{}\n",
            piece(data, "/opponent_clan/union")
        ));
        out.push_str(&format!("对战结果：{}\n", piece(data, "/result")));
        out.push_str(&format!("当前轮数：{}\n", piece(data, "/time")));
        out.push_str(&format!("对战状态：{state}\n"));

        if state == "本盟匹配" || state == "合作联盟" {
            out.push_str(&format!(
                "连输次数：{}：{}\n",
                piece(data, "/losenum/0"),
                piece(data, "/losenum/1")
            ));

            let union = piece(data, "/opponent_clan/union");
            if state == "本盟匹配" && (union == "互刷Z盟" || union == "橘盟互刷") {
                out.push_str(&format!("输赢方式：比{}\n", piece(data, "/method")));
            } else {
                out.push_str(&format!(
                    "上轮积分：{}：{}\n",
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
                    "积分变动：{}\n",
                    piece(data, "/scorechange/score")
                ));
            }

            out.push_str("**********注意**********\n");
            out.push_str(&format!(
                "对手上轮匹配：{}\n",
                piece(data, "/opponent_last_state")
            ));
        }

        out
    }

    fn render_clan(&self, data: &Value) -> String {
        let mut out = String::new();
        out.push_str(&format!("部落标签：{}\n", piece(data, "/tag")));
        out.push_str(&format!("部落名字：{}\n", piece(data, "/name")));
        out.push_str(&format!("部落积分：{}\n", piece(data, "/score")));
        out.push_str(&format!("合作积分：{}\n", piece(data, "/partner_score")));
        out.push_str(&format!("所属联盟：{}\n", piece(data, "/union")));
        out.push_str(&format!("部落状态：{}\n", piece(data, "/state")));
        out.push_str(&format!("加盟时间：{}\n", piece(data, "/create_time")));

        let mut ids = String::from("|");
        for item in data
            .get("openid_set")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            ids.push_str(&piece(&item, "/id"));
            ids.push('|');
        }
        out.push_str(&format!(
            "身份号：{}\n",
            if ids == "|" { "未绑定".to_string() } else { ids }
        ));

        out
    }

    fn render_me(&self, data: &Value) -> String {
        let mut out = format!(
            "\n身份号：{}\n\n********部落如下********\n",
            piece(data, "/openid/id")
        );

        let users = data
            .pointer("/openid/user")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if users.is_empty() {
            out.push_str("该身份号没有绑定部落，请联系管理绑定~\n");
            return out;
        }

        for item in &users {
            out.push_str(&format!(
                "{}\n{}|{}|{}\n",
                piece(item, "/name"),
                piece(item, "/tag"),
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
                    "对战：{}|{}\n",
                    piece(item, "/now_record/opponent_clan/tag"),
                    result
                ));
            }
            out.push('\n');
        }

        out
    }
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
