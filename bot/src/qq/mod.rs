//! QQ 开放平台接入层：消息发送（HTTP）与事件订阅（WebSocket 网关）。

pub mod api;
pub mod gateway;

pub use api::{Api, ImageSource};
pub use gateway::Event;

/// 会话类型。群聊与单聊的接口路径不同，其它逻辑一致。
#[derive(Debug, Clone)]
pub enum Chat {
    Group { open_id: String },
    C2c { open_id: String },
}

impl Chat {
    fn message_path(&self) -> String {
        match self {
            Chat::Group { open_id } => format!("/v2/groups/{open_id}/messages"),
            Chat::C2c { open_id } => format!("/v2/users/{open_id}/messages"),
        }
    }

    fn file_path(&self) -> String {
        match self {
            Chat::Group { open_id } => format!("/v2/groups/{open_id}/files"),
            Chat::C2c { open_id } => format!("/v2/users/{open_id}/files"),
        }
    }
}

/// 收到一条需要处理的指令
#[derive(Debug, Clone)]
pub struct IncomingMessage {
    pub chat: Chat,
    /// QQ 侧消息 ID，回复时作为 msg_id 原样带回
    pub msg_id: String,
    /// 发送者的 openid（群聊里是 member_openid，单聊里是 user_openid）
    pub qq: String,
    /// 原始文本
    pub content: String,
}
