//! QQ 网关：取地址 → 握手 → 鉴权 → 心跳 → 收事件，断线指数退避重连。
//!
//! 协议要点（OpenAPI v2）：
//! - 连上后服务端先下发 `op=10 HELLO`，其中的 `heartbeat_interval` 决定心跳周期；
//! - 客户端发 `op=2 IDENTIFY`，token 形如 `QQBot <access_token>`；
//! - 之后按周期发 `op=1` 心跳（带回最后一次 `s`），服务端回 `op=11`；
//! - `op=0` 是业务事件，`t` 为事件名，`s` 为序号；
//! - `op=7` 要求重连，`op=9` 会话失效（需重新鉴权）。

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::{Api, Chat, IncomingMessage};

#[derive(Debug, Clone)]
pub enum Event {
    Ready { name: String },
    Message(IncomingMessage),
}

#[derive(Debug, Deserialize)]
struct Frame {
    op: i64,
    #[serde(default)]
    s: Option<i64>,
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    d: Value,
}

enum Control {
    Continue,
    HeartbeatNow,
    Reconnect,
}

/// 常驻循环：除非进程被杀，否则一直保持在线
pub async fn run(api: Arc<Api>, intents: u64, tx: mpsc::Sender<Event>) -> ! {
    let mut backoff = 1u64;
    loop {
        match session(&api, intents, &tx).await {
            Ok(()) => {
                tracing::info!("网关连接已结束，1 秒后重连");
                backoff = 1;
            }
            Err(err) => {
                tracing::warn!(error = %err, "网关异常");
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(60);
    }
}

async fn session(api: &Api, intents: u64, tx: &mpsc::Sender<Event>) -> anyhow::Result<()> {
    let url = api.gateway_url().await?;
    tracing::info!(%url, "连接 QQ 网关");

    let (stream, _) = tokio_tungstenite::connect_async(url.as_str()).await?;
    let (mut write, mut read) = stream.split();

    let interval_ms = wait_hello(&mut read).await?;

    let token = api.access_token().await?;
    let identify = json!({
        "op": 2,
        "d": {
            "token": format!("QQBot {token}"),
            "intents": intents,
            "shard": [0, 1],
            "properties": {},
        }
    });
    write.send(Message::text(identify.to_string())).await?;
    tracing::info!(interval_ms, "网关鉴权已发送");

    let mut heartbeat = tokio::time::interval(Duration::from_millis(interval_ms));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_seq: Option<i64> = None;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                let payload = json!({ "op": 1, "d": last_seq });
                write.send(Message::text(payload.to_string())).await?;
            }
            incoming = read.next() => {
                let Some(incoming) = incoming else {
                    tracing::info!("网关连接被对端关闭");
                    return Ok(());
                };
                let message = incoming?;

                match message {
                    Message::Text(text) => {
                        match handle_frame(&text, &mut last_seq, tx).await? {
                            Control::Continue => {}
                            Control::HeartbeatNow => {
                                let payload = json!({ "op": 1, "d": last_seq });
                                write.send(Message::text(payload.to_string())).await?;
                            }
                            Control::Reconnect => {
                                tracing::info!("服务端要求重连");
                                return Ok(());
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        write.send(Message::Pong(payload)).await?;
                    }
                    Message::Close(reason) => {
                        tracing::info!(?reason, "网关收到关闭帧");
                        return Ok(());
                    }
                    _ => {}
                }
            }
        }
    }
}

/// 等服务端 HELLO，返回心跳周期
async fn wait_hello<S>(read: &mut S) -> anyhow::Result<u64>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    // 最多等 5 帧，避免异常服务端把循环卡死
    for _ in 0..5 {
        let Some(message) = read.next().await else {
            anyhow::bail!("连接在 HELLO 前关闭");
        };
        let message = message?;
        let Message::Text(text) = message else {
            continue;
        };
        let frame: Frame = serde_json::from_str(&text)?;
        if frame.op == 10 {
            let interval = frame
                .d
                .get("heartbeat_interval")
                .and_then(Value::as_u64)
                .unwrap_or(30_000);
            return Ok(interval);
        }
    }
    anyhow::bail!("未收到 HELLO 帧")
}

async fn handle_frame(
    text: &str,
    last_seq: &mut Option<i64>,
    tx: &mpsc::Sender<Event>,
) -> anyhow::Result<Control> {
    let frame: Frame = match serde_json::from_str(text) {
        Ok(frame) => frame,
        Err(err) => {
            tracing::debug!(error = %err, "忽略无法解析的网关帧");
            return Ok(Control::Continue);
        }
    };

    if let Some(seq) = frame.s {
        *last_seq = Some(seq);
    }

    match frame.op {
        // 心跳应答
        11 => Ok(Control::Continue),
        // 服务端要求立刻心跳
        1 => Ok(Control::HeartbeatNow),
        // 重连 / 会话失效
        7 | 9 => Ok(Control::Reconnect),
        // 事件分发
        0 => {
            let Some(event_name) = frame.t.as_deref() else {
                return Ok(Control::Continue);
            };

            match event_name {
                "READY" => {
                    let name = frame
                        .d
                        .pointer("/user/username")
                        .and_then(Value::as_str)
                        .unwrap_or("机器人")
                        .to_string();
                    tracing::info!(%name, "机器人已上线");
                    let _ = tx.send(Event::Ready { name }).await;
                }
                "GROUP_AT_MESSAGE_CREATE" => {
                    if let Some(message) = parse_group_message(&frame.d) {
                        let _ = tx.send(Event::Message(message)).await;
                    }
                }
                "C2C_MESSAGE_CREATE" => {
                    if let Some(message) = parse_c2c_message(&frame.d) {
                        let _ = tx.send(Event::Message(message)).await;
                    }
                }
                other => tracing::trace!(event = other, "忽略未订阅事件"),
            }
            Ok(Control::Continue)
        }
        _ => Ok(Control::Continue),
    }
}

fn parse_group_message(data: &Value) -> Option<IncomingMessage> {
    Some(IncomingMessage {
        chat: Chat::Group {
            open_id: data.get("group_openid")?.as_str()?.to_string(),
        },
        msg_id: data.get("id")?.as_str()?.to_string(),
        qq: data.pointer("/author/member_openid")?.as_str()?.to_string(),
        content: data
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

fn parse_c2c_message(data: &Value) -> Option<IncomingMessage> {
    Some(IncomingMessage {
        chat: Chat::C2c {
            open_id: data.pointer("/author/user_openid")?.as_str()?.to_string(),
        },
        msg_id: data.get("id")?.as_str()?.to_string(),
        qq: data.pointer("/author/user_openid")?.as_str()?.to_string(),
        content: data
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}
