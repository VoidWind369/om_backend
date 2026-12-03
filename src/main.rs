use std::sync::Arc;

use axum::http::{header, HeaderValue, Method};
use axum::Router;
use tower::ServiceBuilder;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use om_backend::api::build_router;
use om_backend::config::Config;
use om_backend::state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn,sqlx=warn")),
        )
        .with_target(false)
        .init();

    let config = Config::from_env()?;
    let bind = config.bind.clone();
    let web_dir = config.web_dir.clone();
    tracing::info!(bind = %bind, web_dir = %web_dir, "starting om_backend");

    let state = Arc::new(AppState::new(config).await?);

    sqlx::migrate!("./migrations").run(&state.pool).await?;
    tracing::info!("database migrated");

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(Any)
        .expose_headers([header::CONTENT_TYPE]);

    // Web 前端：托管 web/ 目录。前端用 hash 路由（#/desk 这种），
    // 因此不需要把未知路径回落到 index.html，静态目录找不到就老实返回 404。
    // 静态资源关闭强缓存，避免改完样式刷新还是旧文件。
    let static_service = ServiceBuilder::new()
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ))
        .service(ServeDir::new(&web_dir).append_index_html_on_directories(true));

    let app: Router = build_router()
        .fallback_service(static_service)
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!("listening on http://{bind} (web ui at /)");

    // 取对端地址：身份直登会把它写进日志，方便事后追溯
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}
