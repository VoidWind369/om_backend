//! 橘子科技 QQ 机器人（Rust 版）。
//!
//! 职责只有两件：接 QQ 消息、调 om_backend 接口。
//! 不连数据库、不碰 Redis、不持有 JWT 密钥——这些都在后端。

mod backend;
mod command;
mod config;
mod handlers;
mod image;
mod qq;
mod reply;

use std::sync::Arc;

use tokio::sync::{mpsc, Semaphore};
use tracing_subscriber::EnvFilter;

use backend::Backend;
use config::Config;
use handlers::Handler;
use qq::{Api, Chat, Event, IncomingMessage};
use reply::{with_test_tag, Reply};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv_override().ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,om_qqbot=debug")),
        )
        .with_target(false)
        .init();

    let config = Arc::new(Config::from_env()?);
    tracing::info!(
        app_id = %config.qq_app_id,
        backend = %config.backend_base,
        intents = config.qq_intents,
        concurrency = config.max_concurrency,
        "启动 QQ 机器人"
    );
    if !config.allowed_qq.is_empty() {
        tracing::warn!(count = config.allowed_qq.len(), "启用了 QQ 白名单，仅名单内用户可用");
    }

    let api = Api::new(&config.qq_app_id, &config.qq_app_secret);
    let backend = Backend::new(
        &config.backend_base,
        &config.bot_key,
        config.backend_timeout_secs,
    );
    let handler = Arc::new(Handler::new(api.clone(), backend, config.clone()));

    // 事件通道留足缓冲：一次性涌进来的消息不会顶掉网关的读循环
    let (tx, mut rx) = mpsc::channel::<Event>(256);
    tokio::spawn(qq::gateway::run(api.clone(), config.qq_intents, tx));

    let permits = Arc::new(Semaphore::new(config.max_concurrency.max(1)));

    while let Some(event) = rx.recv().await {
        match event {
            Event::Ready { name } => {
                tracing::info!(%name, "机器人已上线，开始接收指令");
            }
            Event::Message(message) => {
                let handler = handler.clone();
                let permits = permits.clone();
                let test_tag = config.test_tag.clone();
                tokio::spawn(async move {
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    let replies = handler.handle(&message).await;
                    if replies.is_empty() {
                        return;
                    }
                    let api = handler.api().clone();
                    if let Err(err) =
                        send_replies(&api, &message, replies, test_tag.as_deref()).await
                    {
                        tracing::warn!(
                            error = %err,
                            msg_id = %message.msg_id,
                            "发送回复失败"
                        );
                    }
                });
            }
        }
    }

    Ok(())
}

/// 被动回复条数上限（同一 `msg_id`）：群聊 5 条、单聊 4 条。
///
/// 官方限制，超出会返回 40034005 / 40034128。超出部分自动改走主动消息
/// （不带 `msg_id`），保证「查了多少条就发多少条消息」不丢数据。
const PASSIVE_LIMIT_GROUP: usize = 5;
const PASSIVE_LIMIT_C2C: usize = 4;

/// 一条回复的投递方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// 被动回复：带 `msg_id` + `msg_seq`，受平台条数上限约束
    Passive { seq: i64 },
    /// 主动消息：不带 `msg_id`，用于超出上限的部分
    Active,
}

/// 按平台上限分配每条回复的投递方式。
///
/// 前 `limit` 条走被动回复（`msg_seq` 从 1 递增），之后的走主动消息。
/// `count` 是**真正要发**的条数（空回复已在渲染阶段剔除，不占名额）。
fn plan_delivery(is_group: bool, count: usize) -> Vec<Delivery> {
    let limit = if is_group {
        PASSIVE_LIMIT_GROUP
    } else {
        PASSIVE_LIMIT_C2C
    };
    (1..=count)
        .map(|index| {
            if index <= limit {
                Delivery::Passive { seq: index as i64 }
            } else {
                Delivery::Active
            }
        })
        .collect()
}

/// 按顺序发出回复，`msg_seq` 从 1 递增。
///
/// 旧实现把 `msg_seq` 放在模块级全局变量里，多个用户同时发指令时会互相污染，
/// 导致 QQ 侧把不同人的回复判成「同一条消息的重复序号」而丢弃。这里改成
/// 每条消息独立计数，天然满足 QQ「同一 msg_id 序号递增」的要求。
///
/// 一条用户消息里可能含多条指令（连点链接会拼在一条消息里），因此这里要
/// 发出多条回复。前 `PASSIVE_LIMIT_*` 条走被动回复（带 `msg_id`），
/// 再多出来的走主动消息（不带 `msg_id`）——被动回复超出平台条数上限会被拒。
/// 单条发送失败（过期、超限、无权限）不中断后续消息，只记日志。
async fn send_replies(
    api: &Api,
    message: &IncomingMessage,
    replies: Vec<Reply>,
    test_tag: Option<&str>,
) -> anyhow::Result<()> {
    let is_group = matches!(message.chat, Chat::Group { .. });

    // 先渲染：空文本直接跳过，不占用序号、不占被动名额
    let mut prepared: Vec<(Reply, Option<Vec<u8>>, Option<String>)> = Vec::new();
    for reply in replies.into_iter() {
        let image = reply.image_bytes();
        let text = reply
            .render(is_group)
            .map(|body| with_test_tag(body, test_tag));
        if image.is_none() && text.is_none() {
            continue;
        }
        prepared.push((reply, image, text));
    }

    for (delivery, (reply, image, text)) in plan_delivery(is_group, prepared.len())
        .into_iter()
        .zip(prepared)
    {
        let (msg_id, seq) = match delivery {
            Delivery::Passive { seq } => (Some(message.msg_id.as_str()), seq),
            Delivery::Active => (None, 0),
        };

        let result = match (&image, &text) {
            (Some(bytes), _) => {
                api.send_image(&message.chat, msg_id, seq, bytes, test_tag)
                    .await
            }
            (None, Some(body)) => {
                let keyboard = reply.keyboard(is_group);
                api.send_markdown(&message.chat, msg_id, seq, body, keyboard.as_ref())
                    .await
            }
            _ => Ok(()),
        };

        match result {
            Ok(()) => {}
            Err(err) if msg_id.is_some() => {
                // 被动回复失败（msg_id 过期 / 条数超限 / 主动消息权限缺失）：
                // 退回主动消息再试一次，保证这条结果不丢
                tracing::warn!(
                    error = %err,
                    msg_id = %message.msg_id,
                    "被动回复失败，改用主动消息重发"
                );
                if let Err(err) = send_active(api, message, reply, is_group, test_tag).await {
                    tracing::warn!(error = %err, "主动消息重发失败，丢弃这条回复");
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "发送回复失败，丢弃这条回复");
            }
        }
    }

    Ok(())
}

/// 不带 `msg_id` 的主动消息：用于超出被动回复条数上限的部分。
async fn send_active(
    api: &Api,
    message: &IncomingMessage,
    reply: Reply,
    is_group: bool,
    test_tag: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(bytes) = reply.image_bytes() {
        return api
            .send_image(&message.chat, None, 0, &bytes, test_tag)
            .await;
    }
    let Some(body) = reply.render(is_group) else {
        return Ok(());
    };
    let body = with_test_tag(body, test_tag);
    let keyboard = reply.keyboard(is_group);
    api.send_markdown(&message.chat, None, 0, &body, keyboard.as_ref())
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一条消息里查了几条，就要发几条消息——不能因为平台有上限就少发。
    #[test]
    fn every_reply_gets_a_delivery_slot() {
        for (is_group, count) in [
            (false, 1usize),
            (false, 4),
            (false, 7),
            (true, 5),
            (true, 9),
        ] {
            let plan = plan_delivery(is_group, count);
            assert_eq!(
                plan.len(),
                count,
                "{count} 条回复（群聊={is_group}）应各占一个发送位，实际 {}",
                plan.len()
            );
        }
    }

    /// 被动回复的条数不能超过平台上限，超出的改走主动消息
    #[test]
    fn passive_replies_stay_within_platform_limit() {
        // 单聊上限 4
        let c2c = plan_delivery(false, 7);
        assert_eq!(c2c[0], Delivery::Passive { seq: 1 });
        assert_eq!(c2c[3], Delivery::Passive { seq: 4 });
        assert_eq!(c2c[4], Delivery::Active, "第 5 条起应改走主动消息");
        assert_eq!(c2c[6], Delivery::Active);

        // 群聊上限 5
        let group = plan_delivery(true, 9);
        assert_eq!(group[4], Delivery::Passive { seq: 5 });
        assert_eq!(group[5], Delivery::Active, "第 6 条起应改走主动消息");
        assert_eq!(group[8], Delivery::Active);
    }

    /// 被动回复的 msg_seq 必须从 1 连续递增（官方按 msg_id + msg_seq 去重）
    #[test]
    fn passive_seq_increments_from_one() {
        let plan = plan_delivery(true, 5);
        let seqs: Vec<i64> = plan
            .iter()
            .map(|delivery| match delivery {
                Delivery::Passive { seq } => *seq,
                Delivery::Active => 0,
            })
            .collect();
        assert_eq!(seqs, vec![1, 2, 3, 4, 5]);
    }

    /// 没有回复时不发任何消息
    #[test]
    fn no_reply_means_no_delivery() {
        assert!(plan_delivery(false, 0).is_empty());
        assert!(plan_delivery(true, 0).is_empty());
    }
}
