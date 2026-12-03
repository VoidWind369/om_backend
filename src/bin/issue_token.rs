//! 本地/联调用的 token 签发工具。
//!
//! 用法：cargo run --bin issue_token -- '#ABC123' [openid]
//! 说明：读取与主服务相同的 JWT_SECRET，便于在没有微信 code 的环境下调试接口。

use om_backend::auth::create_token;
use om_backend::config::Config;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv_override().ok();
    let openid = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "dev-openid".to_string());
    let config = Config::from_env()?;
    println!("{}", create_token(&config, &openid)?);
    Ok(())
}
