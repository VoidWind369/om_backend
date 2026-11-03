//! JWT 签发与校验。
//!
//! 兼容旧版：HS256，密钥为 `md5(b"leinuococ").hexdigest()` 的字节串，
//! payload 为 `{"openid": "...", "time": <unix 秒>}`，有效期 1 小时。
//! 因此旧小程序里已签发的 token 在新服务上仍然有效，无需强制重新登录。

use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{AppError, AppResult};

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub openid: String,
    pub time: f64,
}

pub fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|v| v.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn create_token(config: &Config, openid: &str) -> AppResult<String> {
    let claims = Claims {
        openid: openid.to_string(),
        time: now_secs(),
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(&config.jwt_secret),
    )
    .map_err(|err| AppError::Internal(format!("jwt encode: {err}")))
}

pub fn verify_token(config: &Config, token: &str) -> AppResult<String> {
    // 旧 token 只带 openid 与签发时间，没有 exp 声明，
    // 因此关闭 jsonwebtoken 默认的 exp 必填校验，沿用「签发后 1 小时内有效」的旧规则。
    let mut validation = Validation::new(Algorithm::HS256);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;

    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(&config.jwt_secret),
        &validation,
    )
    .map_err(|_| AppError::unauthorized("身份验证失败~"))?;

    if now_secs() - data.claims.time < 3600.0 {
        Ok(data.claims.openid)
    } else {
        Err(AppError::unauthorized("身份验证失败~"))
    }
}
