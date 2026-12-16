use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
};
use rand::random;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_postgres::{Client, NoTls};
use tower_http::services::ServeDir;
mod actions;
mod admin;
mod inventory;
type Db = Arc<Mutex<Client>>;
type Api<T> = Result<T, StatusCode>;
const DENY: StatusCode = StatusCode::FORBIDDEN;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const DB: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;
fn hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn key() -> String {
    format!("{:032x}{:032x}", random::<u128>(), random::<u128>())
}
fn valid(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn bearer(h: &HeaderMap) -> Api<String> {
    h.get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| s.len() >= 32)
        .map(hash)
        .ok_or(StatusCode::UNAUTHORIZED)
}
struct User {
    space: String,
    actor: String,
    role: String,
}
async fn user(db: &Client, h: &HeaderMap) -> Api<User> {
    let row=db.query_opt("SELECT space,actor,role FROM principal WHERE digest=$1 AND (expires IS NULL OR expires>now())",&[&bearer(h)?]).await.map_err(|_|DB)?.ok_or(DENY)?;
    Ok(User {
        space: row.get(0),
        actor: row.get(1),
        role: row.get(2),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let (db, connection) = tokio_postgres::connect(&std::env::var("DATABASE_URL")?, NoTls).await?;
    tokio::spawn(async move {
        if connection.await.is_err() {
            eprintln!("database disconnected");
            std::process::exit(1)
        }
    });
    db.batch_execute(include_str!("../schema.sql")).await?;
    let admins: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&std::env::var("AIB_HUB_ADMINS")?)
            .map_err(|_| anyhow::anyhow!("invalid admin config"))?;
    ensure!(!admins.is_empty());
    let mut db = db;
    let bootstrap = db.transaction().await?;
    bootstrap
        .execute("DELETE FROM principal WHERE role='admin'", &[])
        .await?;
    for (space, token) in admins {
        ensure!(valid(&space) && token.len() >= 32);
        bootstrap.execute("INSERT INTO principal(digest,space,actor,role) VALUES($1,$2,'admin','admin') ON CONFLICT(space,actor) DO UPDATE SET digest=excluded.digest",&[&hash(&token),&space]).await?;
    }
    bootstrap.commit().await?;
    db.execute("UPDATE gateways SET epoch=NULL", &[]).await?;
    let app = Router::new()
        .route("/api/execute", post(actions::execute))
        .route("/api/overview", get(inventory::overview))
        .route("/api/manage", post(admin::manage))
        .route("/api/register", post(admin::register))
        .route("/api/link", get(inventory::connect))
        .fallback_service(ServeDir::new(
            std::env::var("AIB_HUB_WEB").unwrap_or_else(|_| "web/dist".into()),
        ))
        .with_state(Arc::new(Mutex::new(db)));
    let bind = std::env::var("AIB_HUB_BIND").unwrap_or_else(|_| "127.0.0.1:7810".into());
    axum::serve(tokio::net::TcpListener::bind(bind).await?, app).await?;
    Ok(())
}
