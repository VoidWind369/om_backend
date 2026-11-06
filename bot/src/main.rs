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
    dotenvy::dotenv().ok();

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

/// 按顺序发出回复，`msg_seq` 从 1 递增。
///
/// 旧实现把 `msg_seq` 放在模块级全局变量里，多个用户同时发指令时会互相污染，
/// 导致 QQ 侧把不同人的回复判成「同一条消息的重复序号」而丢弃。这里改成
/// 每条消息独立计数，天然满足 QQ「同一 msg_id 序号递增」的要求。
async fn send_replies(
    api: &Api,
    message: &IncomingMessage,
    replies: Vec<Reply>,
    test_tag: Option<&str>,
) -> anyhow::Result<()> {
    let is_group = matches!(message.chat, Chat::Group { .. });
    let mut seq: i64 = 0;

    for reply in replies {
        seq += 1;

        if let Some(bytes) = reply.image_bytes() {
            api.send_image(&message.chat, &message.msg_id, seq, &bytes, test_tag)
                .await?;
            continue;
        }

        if let Some(text) = reply.render(is_group) {
            let text = with_test_tag(text, test_tag);
            let keyboard = reply.keyboard(is_group);
            api.send_markdown(&message.chat, &message.msg_id, seq, &text, keyboard.as_ref())
                .await?;
        }
    }

    Ok(())
}
