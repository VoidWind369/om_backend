use axum::routing::MethodRouter;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::state::SharedState;

pub mod accounts;
pub mod admins;
pub mod bot;
pub mod clans;
pub mod dev;
pub mod misc;
pub mod records;
pub mod rounds;
pub mod tickets;

/// 同时注册带/不带结尾斜杠的路径，兼容旧客户端与规范化调用
fn both(router: Router<SharedState>, path: &str, methods: MethodRouter<SharedState>) -> Router<SharedState> {
    router
        .route(path, methods.clone())
        .route(&format!("{path}/"), methods)
}

fn api_routes() -> Router<SharedState> {
    let router = Router::new();

    // ---------------- 首页 / 运维 ----------------
    let router = both(router, "/health", axum::routing::get(misc::health));
    let router = both(router, "/apk/num", axum::routing::get(misc::apk_num));

    // ---------------- 轮次 ----------------
    let router = both(
        router,
        "/time",
        axum::routing::get(rounds::get_time).post(rounds::create_time),
    );
    let router = both(router, "/time/lock", axum::routing::get(rounds::toggle_lock));
    let router = both(
        router,
        "/time/jin",
        axum::routing::get(rounds::get_publish_time).post(rounds::publish_time),
    );
    let router = both(router, "/lanren/time", axum::routing::get(rounds::lanren_time));

    // ---------------- 部落 ----------------
    let router = both(
        router,
        "/user",
        axum::routing::get(clans::get_clan).put(clans::update_clan),
    );
    let router = both(router, "/user/all", axum::routing::get(clans::list_clans));
    let router = both(
        router,
        "/user/update/state",
        axum::routing::post(clans::update_clan_state),
    );
    let router = both(
        router,
        "/user/update/name",
        axum::routing::post(clans::update_clan_name),
    );
    let router = both(
        router,
        "/user/add/openid",
        axum::routing::post(clans::add_contact).delete(clans::remove_contact),
    );
    let router = both(router, "/union/change", axum::routing::put(clans::change_alliance));
    let router = both(router, "/tag/{tag}", axum::routing::get(misc::tag_state));

    // ---------------- 管理员 ----------------
    let router = both(
        router,
        "/user/admin/power",
        axum::routing::get(admins::list_permissions),
    );
    let router = both(
        router,
        "/user/admin",
        axum::routing::get(admins::list_admins).put(admins::update_admin),
    );

    // ---------------- 身份 / 登录 ----------------
    let router = both(router, "/app/token", axum::routing::get(accounts::app_token));
    // 测试阶段的身份直登：DEV_LOGIN=1 时任何人可凭身份号换 token。
    // OAuth 接上后由 /auth/* 取代，并把 DEV_LOGIN 关回 0。
    let router = both(
        router,
        "/dev/token",
        axum::routing::get(dev::dev_token).post(dev::dev_token),
    );
    let router = both(
        router,
        "/app/band/qqbot",
        axum::routing::get(accounts::bind_code).put(accounts::bind_qq),
    );
    let router = both(router, "/openid", axum::routing::get(accounts::get_openid));
    let router = both(
        router,
        "/openid/delete",
        axum::routing::post(accounts::check_openids),
    );
    let router = both(router, "/qq/one", axum::routing::get(accounts::qq_detail));

    // ---------------- 登记（核心） ----------------
    let router = both(
        router,
        "/record",
        axum::routing::get(records::list_records).post(records::create_record),
    );
    let router = both(
        router,
        "/record/delete",
        axum::routing::post(records::delete_record),
    );
    let router = both(
        router,
        "/record/opposite",
        axum::routing::post(records::reverse_result),
    );
    let router = both(
        router,
        "/record/now/time",
        axum::routing::get(records::list_current_round),
    );
    let router = both(
        router,
        "/openid/record",
        axum::routing::get(records::list_my_records),
    );
    let router = both(router, "/find/record", axum::routing::get(records::find_record));
    let router = both(
        router,
        "/score/change",
        axum::routing::get(records::list_score_changes).post(records::create_score_change),
    );

    // ---------------- 逆转券 ----------------
    let router = both(
        router,
        "/sure/win",
        axum::routing::get(tickets::list_tickets).post(tickets::create_tickets),
    );
    let router = both(router, "/sure/win/all", axum::routing::get(tickets::ticket_summary));
    let router = both(
        router,
        "/sure/win/{pk}",
        axum::routing::get(tickets::delete_ticket),
    );

    // ---------------- 数据修复 ----------------
    let router = both(
        router,
        "/init/mysql",
        axum::routing::get(misc::init_placeholder).post(misc::init_score),
    );
    let router = both(
        router,
        "/all/score/update",
        axum::routing::put(misc::bulk_score_update),
    );

    // ---------------- QQ 机器人（服务凭证鉴权，非用户 token） ----------------
    let router = both(router, "/bot/session", axum::routing::get(bot::session));
    let router = both(router, "/bot/band", axum::routing::put(bot::band));
    let router = both(router, "/bot/clan", axum::routing::get(bot::clan));

    router
}

pub fn build_router() -> Router<SharedState> {
    // 旧路径保持原样；同时提供 /api/v1 前缀，方便后续 Web 端与第三方前端接入
    api_routes().nest("/api/v1", api_routes())
}

pub fn envelope(msg: &str, data: Value) -> Json<Value> {
    Json(json!({ "code": true, "msg": msg, "data": data }))
}

pub fn ok(data: Value) -> Json<Value> {
    envelope("修改成功~", data)
}

pub fn ok_msg(msg: &str) -> Json<Value> {
    envelope(msg, Value::Null)
}

pub fn ok_ok(data: Value) -> Json<Value> {
    envelope("Ok", data)
}
