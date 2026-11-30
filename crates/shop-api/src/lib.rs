use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{from_fn_with_state, Next},
    response::{AppendHeaders, IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use platform_kernel::error::{AppError, ErrorBody};
use sqlx::PgPool;
use tower_http::cors::CorsLayer;

/// Session cookie Max-Age matches identity login expiry (30 days).
const SESSION_MAX_AGE_SECS: i64 = 30 * 24 * 60 * 60;
const LOGIN_RATE_LIMIT: u32 = 5;
const LOGIN_RATE_WINDOW: Duration = Duration::from_secs(5 * 60);

#[cfg(feature = "bundle")]
mod embedded;

mod compose;
mod platform_phase;

#[cfg(feature = "web")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../dist/"]
struct TillAssets;

#[derive(Clone)]
struct AppState {
    pool: PgPool,
    /// Platform gateway and manifests (optional until boot completes).
    platform: Option<Arc<PlatformState>>,
    login_limiter: Arc<LoginLimiter>,
}

#[derive(Clone)]
struct PlatformState {
    gateway: Arc<platform_runtime::CapabilityGateway>,
    catalog: Arc<platform_kernel::registry::PluginCatalog>,
    lifecycle: platform_runtime::PluginLifecycle,
    enabled: Arc<platform_runtime::EnabledPlugins>,
    plugin_router: axum::Router,
    /// Owner/admin pool for Phase 9 schema/role provision.
    migration_pool: sqlx::PgPool,
    _stop: Option<tokio::sync::watch::Sender<bool>>,
}

#[derive(Default)]
struct LoginLimiter {
    inner: Mutex<HashMap<String, (u32, Instant)>>,
}

impl LoginLimiter {
    fn key(client: &str, username: &str) -> String {
        format!("{client}\0{}", username.trim().to_ascii_lowercase())
    }

    fn check(&self, client: &str, username: &str) -> Result<(), AppError> {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, (_, started)| now.duration_since(*started) < LOGIN_RATE_WINDOW);
        let key = Self::key(client, username);
        if let Some((count, _)) = map.get(&key) {
            if *count >= LOGIN_RATE_LIMIT {
                return Err(AppError::TooManyRequests(
                    "Too many sign-in attempts. Try again in a few minutes.".into(),
                ));
            }
        }
        Ok(())
    }

    fn fail(&self, client: &str, username: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let key = Self::key(client, username);
        let entry = map.entry(key).or_insert((0, now));
        if now.duration_since(entry.1) >= LOGIN_RATE_WINDOW {
            *entry = (1, now);
        } else {
            entry.0 = entry.0.saturating_add(1);
        }
    }

    fn clear(&self, client: &str, username: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&Self::key(client, username));
    }
}

fn client_key(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("local")
        .to_string()
}

fn cookie_secure(headers: &HeaderMap) -> bool {
    if std::env::var("CHASKA_COOKIE_SECURE").ok().as_deref() == Some("1") {
        return true;
    }
    if std::env::var("CHASKA_ENV").ok().as_deref() == Some("production") {
        return true;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"))
}

fn cors_layer() -> CorsLayer {
    let production = std::env::var("CHASKA_ENV").ok().as_deref() == Some("production");
    let origins: Vec<HeaderValue> = match std::env::var("CHASKA_CORS_ORIGINS") {
        Ok(raw) if !raw.trim().is_empty() => raw
            .split(',')
            .filter_map(|part| HeaderValue::from_str(part.trim()).ok())
            .collect(),
        _ if production => {
            tracing::error!("CHASKA_CORS_ORIGINS is required when CHASKA_ENV=production");
            Vec::new()
        }
        _ => [
            "http://127.0.0.1:1420",
            "http://localhost:1420",
            "http://127.0.0.1:8787",
            "http://localhost:8787",
        ]
        .into_iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect(),
    };
    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::COOKIE,
            header::ACCEPT,
            HeaderName::from_static("idempotency-key"),
        ])
        .allow_credentials(true)
}

pub struct Till {
    url: String,
    shutdown: tokio::sync::oneshot::Sender<()>,
    server: tokio::task::JoinHandle<()>,
    pool: PgPool,
    #[cfg(feature = "bundle")]
    db: Option<embedded::EmbeddedDb>,
}

impl Till {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn stop(self) {
        let _ = self.shutdown.send(());
        let _ = self.server.await;
        self.pool.close().await;
        #[cfg(feature = "bundle")]
        if let Some(db) = self.db {
            db.stop().await;
        }
    }
}

pub async fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--list-plugins") {
        print_plugins();
        return;
    }
    if args.iter().any(|arg| arg == "--list-plugins-json") {
        print_plugins_json();
        return;
    }
    if let Some(mode) = maintenance_mode(&args) {
        if let Err(err) = maintenance(mode, args.iter().any(|arg| arg == "--embedded")).await {
            panic!("{err}");
        }
        return;
    }
    let till = open_with(args.iter().any(|arg| arg == "--embedded"))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    wait_for_stop().await;
    till.stop().await;
}

/// Print the compiled plugin set in dependency order, without opening a database.
/// Used by `cargo xtask plugins list`.
pub fn print_plugins() {
    match platform_kernel::registry::PluginCatalog::build(compose::plugins()) {
        Ok(catalog) => {
            for manifest in catalog.manifests() {
                let requires = manifest
                    .requires
                    .iter()
                    .map(|dependency| format!("{} {}", dependency.id, dependency.version))
                    .collect::<Vec<_>>()
                    .join(", ");
                let suffix = if requires.is_empty() {
                    String::new()
                } else {
                    format!("  requires {requires}")
                };
                println!(
                    "{:<14} {:<8} {}{}",
                    manifest.id.as_str(),
                    manifest.version,
                    manifest.name,
                    suffix
                );
            }
        }
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    }
}

fn print_plugins_json() {
    match platform_kernel::registry::PluginCatalog::build(compose::plugins()) {
        Ok(catalog) => println!(
            "{}",
            serde_json::to_string(&catalog.manifests()).expect("manifest serialization")
        ),
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    }
}

enum Maintenance {
    MigrateOnly,
    PurgePlugin {
        id: String,
        sql: Option<std::path::PathBuf>,
    },
}

fn maintenance_mode(args: &[String]) -> Option<Maintenance> {
    if args.iter().any(|arg| arg == "--migrate-only") {
        return Some(Maintenance::MigrateOnly);
    }
    let position = args.iter().position(|arg| arg == "--purge-plugin")?;
    let id = args.get(position + 1)?.clone();
    let sql = args
        .iter()
        .position(|arg| arg == "--sql")
        .and_then(|index| args.get(index + 1))
        .map(std::path::PathBuf::from);
    Some(Maintenance::PurgePlugin { id, sql })
}

struct MaintenanceDatabase {
    pool: PgPool,
    #[cfg(feature = "bundle")]
    _db: Option<embedded::EmbeddedDb>,
}

async fn open_maintenance_database(
    embedded: bool,
) -> Result<(String, MaintenanceDatabase), String> {
    #[cfg(feature = "bundle")]
    let db = if embedded {
        Some(embedded::EmbeddedDb::start().await?)
    } else {
        None
    };
    #[cfg(feature = "bundle")]
    let database_url = match &db {
        Some(db) => db.url.clone(),
        None => {
            std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is required".to_string())?
        }
    };
    #[cfg(not(feature = "bundle"))]
    let database_url = {
        if embedded {
            return Err(
                "This build has no embedded database. Rebuild with --features bundle".into(),
            );
        }
        std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is required".to_string())?
    };
    let pool = connect(&database_url).await.map_err(|error| {
        format!(
            "Could not open the shop database at {}: {error}",
            database_target(&database_url)
        )
    })?;
    Ok((
        database_url,
        MaintenanceDatabase {
            pool,
            #[cfg(feature = "bundle")]
            _db: db,
        },
    ))
}

/// Apply migrations or drop one plugin's data, then exit. Purge intentionally applies only the
/// core schema and executes cleanup in one transaction; it does not boot business plugins.
async fn maintenance(mode: Maintenance, embedded: bool) -> Result<(), String> {
    let _ = dotenvy::from_filename(".env");
    let _ = dotenvy::from_filename("../../.env");
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();

    let (database_url, database) = open_maintenance_database(embedded).await?;
    match mode {
        Maintenance::MigrateOnly => {
            let platform = platform_runtime::Platform::boot(
                platform_runtime::BootConfig {
                    database_url,
                    database_admin_url: std::env::var("DATABASE_ADMIN_URL").ok(),
                    app_password: std::env::var("PLATFORM_APP_PASSWORD").ok(),
                },
                compose::plugins(),
            )
            .await
            .map_err(|error| error.to_string())?;
            platform.stop();
            tracing::info!("migrations applied");
        }
        Maintenance::PurgePlugin { id, sql } => {
            platform_runtime::migrations::run_owner(
                &database.pool,
                "core",
                platform_runtime::migrations::core::migrations(),
            )
            .await
            .map_err(|error| error.to_string())?;
            let mut tx = database
                .pool
                .begin()
                .await
                .map_err(|error| error.to_string())?;
            if let Some(path) = sql {
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                sqlx::raw_sql(&text)
                    .execute(&mut *tx)
                    .await
                    .map_err(|error| format!("uninstall.sql failed: {error}"))?;
            }
            for statement in [
                "DELETE FROM plugin_settings WHERE plugin_id = $1",
                "DELETE FROM tenant_plugins WHERE plugin_id = $1",
                "DELETE FROM platform_permissions WHERE plugin_id = $1",
                "DELETE FROM platform_migrations WHERE owner = $1",
            ] {
                sqlx::query(statement)
                    .bind(&id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            tx.commit().await.map_err(|error| error.to_string())?;
            tracing::info!(plugin = %id, "plugin purged");
        }
    }
    database.pool.close().await;
    Ok(())
}

pub async fn open() -> Result<Till, String> {
    open_with(true).await
}

/// Build the full application router, including plugin routes, without binding a socket.
/// Intended for integration tests that exercise the platform-backed HTTP surface.
pub async fn build_app(database_url: &str) -> Result<Router, String> {
    let pool = connect(database_url)
        .await
        .map_err(|error| error.to_string())?;
    let platform = boot_platform(database_url).await;
    Ok(build_router_with_platform(pool, platform))
}

/// Open the shop database and apply the legacy schema migrations.
pub async fn connect(database_url: &str) -> Result<PgPool, AppError> {
    let pool = PgPool::connect(database_url).await?;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .map_err(|err| AppError::BadRequest(err.to_string()))?;
    Ok(pool)
}

/// Host and port from a database URL, without the user or password.
fn database_target(url: &str) -> String {
    let after_scheme = url.split("://").nth(1).unwrap_or(url);
    let host = after_scheme.split('@').nth(1).unwrap_or(after_scheme);
    host.split(['/', '?']).next().unwrap_or(host).to_string()
}

/// Windows builds pass the small program that starts Postgres with no terminal.
pub fn set_pg_launcher(bytes: &'static [u8]) {
    #[cfg(feature = "bundle")]
    embedded::set_pg_launcher(bytes);
    #[cfg(not(feature = "bundle"))]
    let _ = bytes;
}

async fn open_with(embedded: bool) -> Result<Till, String> {
    let _ = dotenvy::from_filename(".env");
    let _ = dotenvy::from_filename("../../.env");
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();

    #[cfg(feature = "bundle")]
    let db = if embedded {
        Some(embedded::EmbeddedDb::start().await?)
    } else {
        None
    };
    #[cfg(feature = "bundle")]
    let database_url = match &db {
        Some(db) => db.url.clone(),
        None => {
            std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is required".to_string())?
        }
    };
    #[cfg(not(feature = "bundle"))]
    let database_url = {
        if embedded {
            return Err(
                "This build has no embedded database. Rebuild with --features bundle".into(),
            );
        }
        std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is required".to_string())?
    };
    let pool = connect(&database_url).await.map_err(|err| {
        format!(
            "Could not open the shop database at {}: {err}",
            database_target(&database_url)
        )
    })?;
    let platform = boot_platform(&database_url).await;
    #[cfg(feature = "web")]
    let has_platform = platform.is_some();
    let app = build_router_with_platform(pool.clone(), platform);
    #[cfg(feature = "web")]
    let app = if has_platform { app } else { serve_till(app) };
    #[cfg(not(feature = "web"))]
    let app = app;

    let addr: SocketAddr = std::env::var("API_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8787".into())
        .parse()
        .map_err(|_| "API_ADDR is not a socket address".to_string())?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|err| format!("could not listen on {addr}: {err}"))?;
    let bound = listener
        .local_addr()
        .map_err(|err| format!("could not read the listen address: {err}"))?;
    tracing::info!("Till listening on http://{bound}");
    let (shutdown, shutdown_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });
    Ok(Till {
        url: format!("http://{bound}"),
        shutdown,
        server,
        pool,
        #[cfg(feature = "bundle")]
        db,
    })
}

async fn wait_for_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(signal) => signal,
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn boot_platform(database_url: &str) -> Option<std::sync::Arc<PlatformState>> {
    use platform_runtime::{BootConfig, Platform};
    use std::sync::Arc;

    let plugins = compose::plugins();
    let admin_url = std::env::var("DATABASE_ADMIN_URL").ok();
    match Platform::boot(
        BootConfig {
            database_url: database_url.to_string(),
            database_admin_url: admin_url,
            app_password: std::env::var("PLATFORM_APP_PASSWORD").ok(),
        },
        plugins,
    )
    .await
    {
        Ok(platform) => {
            let migration_pool = platform.migration_pool().clone();
            let platform_runtime::Platform {
                gateway,
                catalog,
                lifecycle,
                enabled,
                #[cfg(feature = "web")]
                    plugin_router: _,
                #[cfg(not(feature = "web"))]
                plugin_router,
                #[cfg(feature = "web")]
                plugin_routes,
                #[cfg(not(feature = "web"))]
                    plugin_routes: _,
                stop_dispatcher,
                ..
            } = platform;
            #[cfg(feature = "web")]
            let plugin_router = {
                use axum_frontend::{embed_router_with, SpaOptions};
                plugin_routes.router_with_fallback(embed_router_with::<TillAssets>(
                    SpaOptions::new().exclude(["/api"]).immutable(["/assets/"]),
                ))
            };
            Some(Arc::new(PlatformState {
                gateway: Arc::new(gateway),
                catalog,
                lifecycle,
                enabled,
                plugin_router,
                migration_pool,
                _stop: stop_dispatcher,
            }))
        }
        Err(err) => {
            tracing::error!(error = %err, "platform boot failed");
            None
        }
    }
}

/// Build the HTTP router for the till API. Used by the server and by characterization tests.
pub fn build_router(pool: PgPool) -> Router {
    build_router_inner(pool, None)
}

fn build_router_with_platform(
    pool: PgPool,
    platform: Option<std::sync::Arc<PlatformState>>,
) -> Router {
    build_router_inner(pool, platform)
}

fn build_router_inner(pool: PgPool, platform: Option<std::sync::Arc<PlatformState>>) -> Router {
    let plugin_router = platform
        .as_ref()
        .map(|platform| platform.plugin_router.clone())
        .unwrap_or_default();
    let state = AppState {
        pool: pool.clone(),
        platform,
        login_limiter: Arc::new(LoginLimiter::default()),
    };
    let authenticated = Router::new()
        .route("/api/logout", post(post_logout))
        .route("/api/session", get(get_session))
        .route("/api/v1/identity/logout", post(post_identity_logout))
        .route(
            "/api/v1/platform/settings/{plugin_id}",
            get(get_plugin_settings).put(put_plugin_settings),
        )
        .route("/api/v1/platform/shop", put(put_shop_profile))
        .route("/api/bootstrap", get(get_bootstrap))
        .route("/api/users", get(get_users).post(post_user))
        .route("/api/users/{id}", put(put_user).delete(delete_user))
        .route("/api/v1/platform/manifest", get(get_platform_manifest))
        .route("/api/v1/platform/tokens", post(post_platform_token))
        .route("/api/v1/platform/plugins/{id}", put(put_platform_plugin))
        .route(
            "/api/v1/platform/declarative/{id}",
            put(put_platform_declarative),
        )
        .route("/api/v1/platform/sandbox/{id}", put(put_platform_sandbox))
        .route(
            "/api/v1/platform/kv/{plugin_id}/{key}",
            get(get_plugin_kv).put(put_plugin_kv).delete(delete_plugin_kv),
        )
        .route(
            "/api/v1/platform/entities/{plugin_id}/{entity}",
            get(platform_phase::list_plugin_entities).put(platform_phase::upsert_plugin_entity),
        )
        .route(
            "/api/v1/platform/entities/{plugin_id}/{entity}/{id}",
            get(platform_phase::get_plugin_entity).delete(platform_phase::delete_plugin_entity),
        )
        .route(
            "/api/v1/platform/registry",
            get(platform_phase::get_platform_registry),
        )
        .route(
            "/api/v1/platform/registry/install",
            post(platform_phase::post_platform_registry_install),
        )
        .route(
            "/api/v1/platform/builder/context",
            get(platform_phase::get_builder_context),
        )
        .route(
            "/api/v1/platform/builder/drafts",
            get(platform_phase::get_builder_drafts),
        )
        .route(
            "/api/v1/platform/builder/drafts/{source}/{id}",
            get(platform_phase::get_builder_draft)
                .delete(platform_phase::delete_builder_draft),
        )
        .route(
            "/api/v1/platform/builder/complete",
            post(platform_phase::post_builder_complete),
        )
        .route(
            "/api/v1/platform/builder/stage",
            post(platform_phase::post_builder_stage),
        )
        .route(
            "/api/v1/platform/builder/dry-run",
            post(platform_phase::post_builder_dry_run),
        )
        .route(
            "/api/v1/platform/builder/approve",
            post(platform_phase::post_builder_approve),
        )
        .route(
            "/api/v1/platform/builder/rollback",
            post(platform_phase::post_builder_rollback),
        )
        .route("/api/v1/capabilities", get(get_capabilities))
        .route(
            "/api/v1/capabilities/{id}/invoke",
            post(post_capability_invoke),
        )
        .route("/api/v1/mcp", get(get_mcp_descriptor))
        .merge(plugin_router.with_state(()))
        .layer(from_fn_with_state(state.clone(), require_user));

    Router::new()
        .route("/api/login", post(post_login))
        .route("/api/v1/identity/login", post(post_identity_login))
        // Phase 10: sandboxed iframes load UI without cookies (no allow-same-origin).
        .route(
            "/plugin-ui/{plugin_id}/{*path}",
            get(platform_phase::get_plugin_ui_asset),
        )
        .route(
            "/plugin-sdk/chaska-ui.js",
            get(platform_phase::get_plugin_sdk_js),
        )
        .merge(authenticated)
        .layer(cors_layer())
        .with_state(state)
}

#[cfg(feature = "web")]
fn serve_till(api: Router) -> Router {
    use axum_frontend::{embed_router_with, SpaOptions};
    api.merge(embed_router_with::<TillAssets>(
        SpaOptions::new().exclude(["/api"]).immutable(["/assets/"]),
    ))
}

#[derive(serde::Serialize)]
struct BootstrapStatus {
    needs_user: bool,
    shop_name: String,
}

async fn get_bootstrap(State(state): State<AppState>) -> Result<Json<BootstrapStatus>, ApiError> {
    let profile = platform_runtime::shop_profile::load(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
    )
    .await
    .map_err(lift_platform)?;
    Ok(Json(BootstrapStatus {
        needs_user: platform_identity::needs_first_user(
            &state.pool,
            platform_kernel::context::TenantId::DEFAULT,
        )
        .await
        .map_err(|err| ApiError(lift_platform(err)))?,
        shop_name: profile.name,
    }))
}

fn lift_platform(err: platform_kernel::error::AppError) -> AppError {
    match err {
        platform_kernel::error::AppError::BadRequest(message) => AppError::BadRequest(message),
        platform_kernel::error::AppError::NotFound(message) => AppError::NotFound(message),
        platform_kernel::error::AppError::Unauthorized(message) => AppError::Unauthorized(message),
        platform_kernel::error::AppError::Forbidden(message) => AppError::Forbidden(message),
        platform_kernel::error::AppError::Conflict(message) => AppError::Conflict(message),
        platform_kernel::error::AppError::TooManyRequests(message) => {
            AppError::TooManyRequests(message)
        }
        platform_kernel::error::AppError::Db(error) => AppError::Db(error),
    }
}

async fn post_identity_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<platform_identity::LoginForm>,
) -> Result<Json<platform_identity::LoginSession>, ApiError> {
    let client = client_key(&headers);
    state.login_limiter.check(&client, &body.name)?;
    match platform_identity::login(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        &body,
    )
    .await
    {
        Ok(session) => {
            state.login_limiter.clear(&client, &body.name);
            Ok(Json(session))
        }
        Err(err) => {
            state.login_limiter.fail(&client, &body.name);
            Err(ApiError(lift_platform(err)))
        }
    }
}

async fn post_identity_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    platform_identity::logout(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        token,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_plugin_settings(
    State(state): State<AppState>,
    Path(plugin_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        platform_kernel::context::Actor::system(),
        true,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let value = platform_runtime::settings::load(&mut tx, &plugin_id)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(value))
}

async fn put_shop_profile(
    State(state): State<AppState>,
    Json(body): Json<platform_runtime::shop_profile::ShopProfileForm>,
) -> Result<Json<platform_runtime::shop_profile::ShopProfile>, ApiError> {
    platform_runtime::shop_profile::save(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        &body,
    )
    .await
    .map(Json)
    .map_err(|err| ApiError(lift_platform(err)))
}

async fn put_plugin_settings(
    State(state): State<AppState>,
    Path(plugin_id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        platform_kernel::context::Actor::system(),
        false,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let schema = state.platform.as_ref().and_then(|platform| {
        platform
            .catalog
            .manifests()
            .iter()
            .find(|m| m.id.as_str() == plugin_id)
            .and_then(|m| m.settings_schema.clone())
    });
    platform_runtime::data_api::save_settings(&mut tx, &plugin_id, schema.as_ref(), &body)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(body))
}

async fn post_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<platform_identity::LoginForm>,
) -> Result<
    (
        AppendHeaders<[(header::HeaderName, HeaderValue); 1]>,
        Json<platform_identity::LoginSession>,
    ),
    ApiError,
> {
    let client = client_key(&headers);
    state.login_limiter.check(&client, &body.name)?;
    let session = match platform_identity::login(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        &body,
    )
    .await
    {
        Ok(session) => {
            state.login_limiter.clear(&client, &body.name);
            session
        }
        Err(err) => {
            state.login_limiter.fail(&client, &body.name);
            return Err(ApiError(lift_platform(err)));
        }
    };
    Ok((
        AppendHeaders([(
            header::SET_COOKIE,
            session_cookie(&session.token, false, cookie_secure(&headers)),
        )]),
        Json(session),
    ))
}

async fn post_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<
    (
        AppendHeaders<[(header::HeaderName, HeaderValue); 1]>,
        StatusCode,
    ),
    ApiError,
> {
    let token = session_token(&headers);
    if !token.is_empty() {
        platform_identity::logout(
            &state.pool,
            platform_kernel::context::TenantId::DEFAULT,
            &token,
        )
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    }
    Ok((
        AppendHeaders([(
            header::SET_COOKIE,
            session_cookie("", true, cookie_secure(&headers)),
        )]),
        StatusCode::NO_CONTENT,
    ))
}

async fn get_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<platform_identity::UserView>, ApiError> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await
        .map_err(lift_platform)?;
    Ok(Json(platform_identity::UserView {
        id: user.user_id,
        name: user.name,
        role: user.role,
        active: true,
    }))
}

fn session_token(headers: &HeaderMap) -> String {
    if let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        return token.to_string();
    }
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookie| {
            cookie.split(';').find_map(|part| {
                let part = part.trim();
                part.strip_prefix("till_session=")
                    .map(str::trim)
                    .filter(|token| !token.is_empty())
                    .map(str::to_string)
            })
        })
        .unwrap_or_default()
}

fn session_cookie(token: &str, clear: bool, secure: bool) -> HeaderValue {
    let secure_flag = if secure { "; Secure" } else { "" };
    let value = if clear {
        format!("till_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_flag}")
    } else {
        format!(
            "till_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={SESSION_MAX_AGE_SECS}{secure_flag}"
        )
    };
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static(""))
}

async fn require_user(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let method = request.method().clone();
    let open = !path.starts_with("/api")
        || (method == Method::POST
            && matches!(
                path.as_str(),
                "/api/login" | "/api/logout" | "/api/v1/identity/login" | "/api/v1/identity/logout"
            ))
        || (method == Method::GET && path == "/api/bootstrap");
    if open {
        return next.run(request).await;
    }
    if method == Method::POST && path == "/api/users" {
        match platform_identity::needs_first_user(
            &state.pool,
            platform_kernel::context::TenantId::DEFAULT,
        )
        .await
        .map_err(lift_platform)
        {
            Ok(true) => return next.run(request).await,
            Ok(false) => {}
            Err(error) => return ApiError(error).into_response(),
        }
    }
    match platform_runtime::http::auth::resolve_session(
        &state.pool,
        &session_token(request.headers()),
    )
    .await
    {
        Ok(user) => {
            if let Some(permission) = required_core_permission(&method, &path) {
                if !user.actor().has_permission(permission) {
                    return ApiError(platform_kernel::error::AppError::Forbidden(
                        "You do not have permission for this action.".into(),
                    ))
                    .into_response();
                }
            }
            request.extensions_mut().insert(user);
            next.run(request).await
        }
        Err(error) => ApiError(error).into_response(),
    }
}

fn required_core_permission(method: &Method, path: &str) -> Option<&'static str> {
    if path == "/api/users" && *method == Method::POST
        || path.starts_with("/api/users/") && matches!(*method, Method::PUT | Method::DELETE)
    {
        Some("users.write")
    } else if path == "/api/v1/platform/tokens" && *method == Method::POST {
        Some("platform.tokens.manage")
    } else if path.starts_with("/api/v1/platform/plugins/") && *method == Method::PUT {
        Some("platform.plugins.manage")
    } else if path.starts_with("/api/v1/platform/declarative/") && *method == Method::PUT {
        Some("platform.plugins.manage")
    } else if path.starts_with("/api/v1/platform/sandbox/") && *method == Method::PUT {
        Some("platform.plugins.manage")
    } else if path == "/api/users" && *method == Method::GET {
        Some("users.write")
    } else if (path == "/api/v1/platform/shop" || path.starts_with("/api/v1/platform/settings/"))
        && matches!(*method, Method::GET | Method::PUT)
    {
        Some("settings.write")
    } else if path.starts_with("/api/v1/platform/kv/")
        && matches!(*method, Method::GET | Method::PUT | Method::DELETE)
    {
        Some("settings.write")
    } else if path.starts_with("/api/v1/platform/entities/")
        && matches!(*method, Method::GET | Method::PUT | Method::DELETE)
    {
        Some("settings.write")
    } else if path.starts_with("/api/v1/platform/registry")
        && matches!(*method, Method::GET | Method::POST)
    {
        Some("platform.plugins.manage")
    } else if path.starts_with("/api/v1/platform/builder/")
        && matches!(*method, Method::GET | Method::POST | Method::DELETE)
    {
        Some("platform.plugins.manage")
    } else {
        None
    }
}

async fn get_users(
    State(state): State<AppState>,
) -> Result<Json<Vec<platform_identity::UserView>>, ApiError> {
    platform_identity::list_users(&state.pool, platform_kernel::context::TenantId::DEFAULT)
        .await
        .map(Json)
        .map_err(|err| ApiError(lift_platform(err)))
}

async fn post_user(
    State(state): State<AppState>,
    Json(body): Json<platform_identity::UserForm>,
) -> Result<Json<Vec<platform_identity::UserView>>, ApiError> {
    platform_identity::save_user(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        None,
        &body,
    )
    .await
    .map_err(lift_platform)?;
    get_users(State(state)).await
}

async fn put_user(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Json(body): Json<platform_identity::UserForm>,
) -> Result<Json<Vec<platform_identity::UserView>>, ApiError> {
    platform_identity::save_user(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        Some(id),
        &body,
    )
    .await
    .map_err(lift_platform)?;
    get_users(State(state)).await
}

async fn delete_user(
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> Result<Json<Vec<platform_identity::UserView>>, ApiError> {
    platform_identity::disable_user(&state.pool, platform_kernel::context::TenantId::DEFAULT, id)
        .await
        .map_err(lift_platform)?;
    get_users(State(state)).await
}

#[derive(serde::Deserialize)]
struct TokenForm {
    name: String,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    allow_destructive: bool,
}

async fn post_platform_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TokenForm>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await?;
    let actor = user.actor();
    let (token, id) = platform_identity::create_api_token(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        actor,
        &body.name,
        &body.permissions,
        body.allow_destructive,
    )
    .await
    .map_err(|e| ApiError(lift_platform(e)))?;
    Ok(Json(serde_json::json!({ "id": id, "token": token })))
}

#[derive(serde::Deserialize)]
struct PluginToggle {
    enabled: bool,
}

#[allow(clippy::result_large_err)]
async fn put_platform_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PluginToggle>,
) -> Result<StatusCode, Response> {
    let Some(platform) = &state.platform else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "Platform is not available."})),
        )
            .into_response());
    };
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await
        .map_err(|err| ApiError(err).into_response())?;
    let actor = user.actor();
    platform_runtime::admin::set_plugin_enabled(
        &platform.lifecycle,
        platform_kernel::context::TenantId::DEFAULT,
        actor,
        &id,
        body.enabled,
    )
    .await
    .map_err(|err| {
        let status =
            StatusCode::from_u16(err.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(serde_json::json!({"error": err.to_string()}))).into_response()
    })?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_mcp_descriptor(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await?;
    let Some(platform) = &state.platform else {
        return Ok(Json(serde_json::json!({ "tools": [] })));
    };
    let gateway = &platform.gateway;
    let enabled = platform
        .enabled
        .ids(user.tenant_id)
        .await
        .map_err(platform_to_api)?;
    let tools: Vec<_> = gateway.list_for_enabled(&user, true, &enabled).into_iter()
        .map(|cap| {
            serde_json::json!({
                "name": cap.id,
                "description": cap.description,
                "inputSchema": cap.input_schema,
                "annotations": {
                    "readOnlyHint": matches!(cap.effect, platform_kernel::capability::CapabilityEffect::Read),
                    "destructiveHint": matches!(cap.effect, platform_kernel::capability::CapabilityEffect::Destructive),
                }
            })
        }).collect();
    Ok(Json(serde_json::json!({
        "name": "chaska-platform",
        "version": "0.1.0",
        "tools": tools
    })))
}

async fn get_platform_manifest(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Some(platform) = &state.platform else {
        return Ok(Json(serde_json::json!({
            "tenant_id": "00000000-0000-4000-8000-000000000001",
            "plugins": [],
            "permissions": []
        })));
    };
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await?;
    let tenant_id = platform_kernel::context::TenantId::DEFAULT;
    let enabled = platform
        .enabled
        .ids(tenant_id)
        .await
        .map_err(platform_to_api)?;
    let manifests = platform.catalog.manifests();
    let available: Vec<_> = manifests
        .iter()
        .map(|manifest| {
            serde_json::json!({
                "id": manifest.id,
                "name": manifest.name,
                "version": manifest.version.to_string(),
                "description": manifest.description,
                "consents": manifest.consents,
                "enabled": enabled.contains(&manifest.id),
                "settings_schema": manifest.settings_schema,
            })
        })
        .collect();
    let mut decl_tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        tenant_id,
        platform_kernel::context::Actor::system(),
        true,
    )
    .await
    .map_err(platform_to_api)?;
    let decl_listed = platform_runtime::declarative::DeclarativeStore::list(&mut decl_tx)
        .await
        .map_err(platform_to_api)?;
    let sandbox_listed = platform_runtime::sandbox::SandboxStore::list(&mut decl_tx)
        .await
        .map_err(platform_to_api)?;
    let sandbox_bridges = platform_runtime::sandbox::SandboxStore::ui_bridge_plugins(&mut decl_tx)
        .await
        .map_err(platform_to_api)?;
    let _ = decl_tx.commit().await;
    let decl_enabled: Vec<_> = decl_listed
        .iter()
        .filter_map(|(entry, enabled)| enabled.then_some(entry.clone()))
        .collect();
    let declarative = platform_runtime::declarative::compose_manifest_extras(&decl_enabled);
    let declarative_available: Vec<_> = decl_listed
        .iter()
        .map(|(entry, enabled)| {
            serde_json::json!({
                "id": entry.package.id,
                "name": entry.package.name,
                "version": entry.package.version,
                "description": entry.package.description,
                "enabled": enabled,
                "permissions": entry.package.permissions,
                "granted_permissions": entry.granted_permissions,
            })
        })
        .collect();
    let sandbox_available: Vec<_> = sandbox_listed
        .into_iter()
        .map(|row| {
            let ui_index = std::path::Path::new(&row.wasm_path)
                .parent()
                .map(|p| p.join("ui").join("index.html"));
            let has_ui = ui_index.as_ref().is_some_and(|p| p.is_file())
                || row
                    .manifest
                    .get("package")
                    .and_then(|p| p.get("ui"))
                    .is_some();
            serde_json::json!({
                "id": row.package_id,
                "name": row.manifest.get("name").and_then(|v| v.as_str()).unwrap_or(&row.package_id),
                "version": row.version,
                "description": row.manifest.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                "enabled": row.enabled,
                "permissions": row.manifest.get("permissions").cloned().unwrap_or(serde_json::json!([])),
                "granted_permissions": row.granted_permissions,
                "settings_schema": row.manifest.get("settings_schema").cloned().unwrap_or(serde_json::json!({})),
                "ui": row.manifest.get("ui").cloned().unwrap_or(serde_json::json!({})),
                "has_ui": has_ui,
            })
        })
        .collect();
    // Include bridged plugins in active nav/settings so till UI works with Tier A gift off.
    let mut active: Vec<_> = manifests
        .iter()
        .filter(|manifest| enabled.contains(&manifest.id))
        .cloned()
        .collect();
    for bridge in &sandbox_bridges {
        if let Ok(id) = platform_kernel::manifest::PluginId::parse(bridge) {
            if !active.iter().any(|m| m.id == id) {
                if let Some(manifest) = manifests.iter().find(|m| m.id == id) {
                    active.push((*manifest).clone());
                }
            }
        }
    }
    let nav: Vec<_> = active
        .iter()
        .flat_map(|manifest| manifest.nav.clone())
        .collect();
    let settings_pages: Vec<_> = active
        .iter()
        .flat_map(|manifest| manifest.settings_pages.clone())
        .collect();
    let report_pages: Vec<_> = active
        .iter()
        .flat_map(|manifest| manifest.report_pages.clone())
        .collect();
    Ok(Json(serde_json::json!({
        "tenant_id": tenant_id.to_string(),
        "plugins": active,
        "available": available,
        "permissions": user.permissions,
        "nav": nav,
        "settings_pages": settings_pages,
        "report_pages": report_pages,
        "declarative": declarative,
        "declarative_available": declarative_available,
        "sandbox_available": sandbox_available,
        "sandbox_bridges": sandbox_bridges,
    })))
}

#[derive(serde::Deserialize)]
struct DeclarativeToggle {
    enabled: bool,
    #[serde(default)]
    granted_permissions: Vec<String>,
}

#[allow(clippy::result_large_err)]
async fn put_platform_declarative(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<DeclarativeToggle>,
) -> Result<StatusCode, Response> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await
        .map_err(|err| ApiError(err).into_response())?;
    let tenant_id = platform_kernel::context::TenantId::DEFAULT;
    let mut tx =
        platform_kernel::context::TenantTx::begin_with(&state.pool, tenant_id, user.actor(), false)
            .await
            .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    let grants = if body.granted_permissions.is_empty() && body.enabled {
        // Grant whatever the package requests when enabling without an explicit list.
        let listed = platform_runtime::declarative::DeclarativeStore::list(&mut tx)
            .await
            .map_err(|err| ApiError(lift_platform(err)).into_response())?;
        listed
            .into_iter()
            .find(|(entry, _)| entry.package.id == id)
            .map(|(entry, _)| entry.package.permissions)
            .unwrap_or_default()
    } else {
        body.granted_permissions
    };
    platform_runtime::declarative::DeclarativeStore::set_enabled(
        &mut tx,
        tenant_id,
        &id,
        body.enabled,
        &grants,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    Ok(StatusCode::NO_CONTENT)
}

#[allow(clippy::result_large_err)]
async fn put_platform_sandbox(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<DeclarativeToggle>,
) -> Result<StatusCode, Response> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await
        .map_err(|err| ApiError(err).into_response())?;
    let tenant_id = platform_kernel::context::TenantId::DEFAULT;
    let mut tx =
        platform_kernel::context::TenantTx::begin_with(&state.pool, tenant_id, user.actor(), false)
            .await
            .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    let grants = if body.granted_permissions.is_empty() && body.enabled {
        let listed = platform_runtime::sandbox::SandboxStore::list(&mut tx)
            .await
            .map_err(|err| ApiError(lift_platform(err)).into_response())?;
        listed
            .into_iter()
            .find(|row| row.package_id == id)
            .and_then(|row| {
                serde_json::from_value::<Vec<String>>(
                    row.manifest
                        .get("permissions")
                        .cloned()
                        .unwrap_or(serde_json::json!([])),
                )
                .ok()
            })
            .unwrap_or_default()
    } else {
        body.granted_permissions
    };
    let entities = {
        let listed = platform_runtime::sandbox::SandboxStore::list(&mut tx)
            .await
            .map_err(|err| ApiError(lift_platform(err)).into_response())?;
        listed
            .into_iter()
            .find(|row| row.package_id == id)
            .and_then(|row| {
                row.manifest
                    .get("entities")
                    .and_then(|v| v.as_array())
                    .cloned()
            })
            .unwrap_or_default()
    };
    platform_runtime::sandbox::SandboxStore::set_enabled(
        &mut tx,
        tenant_id,
        &id,
        body.enabled,
        &grants,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)).into_response())?;
    if let Some(platform) = &state.platform {
        let _ = platform_runtime::plugin_schema::provision(
            &platform.migration_pool,
            &id,
            &entities,
        )
        .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn get_plugin_kv(
    State(state): State<AppState>,
    Path((plugin_id, key)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        platform_kernel::context::Actor::system(),
        true,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    let value = platform_runtime::data_api::KvStore::get(&mut tx, &plugin_id, &key)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?
        .unwrap_or(serde_json::Value::Null);
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(Json(value))
}

async fn put_plugin_kv(
    State(state): State<AppState>,
    Path((plugin_id, key)): Path<(String, String)>,
    Json(body): Json<serde_json::Value>,
) -> Result<StatusCode, ApiError> {
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        platform_kernel::context::Actor::system(),
        false,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    platform_runtime::data_api::KvStore::put(
        &mut tx,
        platform_kernel::context::TenantId::DEFAULT,
        &plugin_id,
        &key,
        &body,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_plugin_kv(
    State(state): State<AppState>,
    Path((plugin_id, key)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let mut tx = platform_kernel::context::TenantTx::begin_with(
        &state.pool,
        platform_kernel::context::TenantId::DEFAULT,
        platform_kernel::context::Actor::system(),
        false,
    )
    .await
    .map_err(|err| ApiError(lift_platform(err)))?;
    platform_runtime::data_api::KvStore::delete(&mut tx, &plugin_id, &key)
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    tx.commit()
        .await
        .map_err(|err| ApiError(lift_platform(err)))?;
    Ok(StatusCode::NO_CONTENT)
}

fn platform_to_api(err: platform_kernel::error::AppError) -> ApiError {
    ApiError(lift_platform(err))
}

#[cfg(test)]
mod tests {
    use super::required_core_permission;
    use axum::http::Method;

    #[test]
    fn core_admin_routes_require_declared_permissions() {
        assert_eq!(
            required_core_permission(&Method::GET, "/api/users"),
            Some("users.write")
        );
        assert_eq!(
            required_core_permission(&Method::POST, "/api/users"),
            Some("users.write")
        );
        assert_eq!(
            required_core_permission(&Method::DELETE, "/api/users/7"),
            Some("users.write")
        );
        assert_eq!(
            required_core_permission(&Method::GET, "/api/bootstrap"),
            None
        );
        assert_eq!(
            required_core_permission(&Method::POST, "/api/v1/platform/tokens"),
            Some("platform.tokens.manage")
        );
    }
}

async fn get_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await?;
    let Some(platform) = &state.platform else {
        return Ok(Json(serde_json::json!({ "capabilities": [] })));
    };
    let gateway = &platform.gateway;
    let enabled = platform
        .enabled
        .ids(user.tenant_id)
        .await
        .map_err(platform_to_api)?;
    let caps = gateway.list_for_enabled(&user, false, &enabled);
    Ok(Json(serde_json::json!({ "capabilities": caps })))
}

#[derive(serde::Deserialize)]
struct InvokeBody {
    #[serde(default)]
    input: serde_json::Value,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    confirm: Option<bool>,
}

async fn post_capability_invoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<InvokeBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = platform_runtime::http::auth::resolve_session(&state.pool, &session_token(&headers))
        .await?;
    let Some(platform) = &state.platform else {
        return Err(AppError::NotFound("Platform is not available.".into()).into());
    };
    let allow_destructive = user.actor().has_permission("platform.admin");
    let enabled = platform
        .enabled
        .ids(user.tenant_id)
        .await
        .map_err(platform_to_api)?;
    let gateway = &platform.gateway;
    if !gateway
        .registry
        .owner(&id)
        .is_some_and(|owner| enabled.contains(owner))
    {
        return Err(AppError::NotFound("Unknown capability.".into()).into());
    }
    let mut input = body.input;
    if let Some(confirm) = body.confirm {
        if let Some(obj) = input.as_object_mut() {
            obj.insert("confirm".into(), serde_json::json!(confirm));
        }
    }
    let output = gateway
        .invoke(
            &user,
            &id,
            input,
            body.idempotency_key.as_deref(),
            allow_destructive,
        )
        .await
        .map_err(|e| {
            ApiError(match e {
                platform_kernel::error::AppError::BadRequest(m) => AppError::BadRequest(m),
                platform_kernel::error::AppError::NotFound(m) => AppError::NotFound(m),
                platform_kernel::error::AppError::Unauthorized(m) => AppError::Unauthorized(m),
                platform_kernel::error::AppError::Forbidden(m) => AppError::Forbidden(m),
                platform_kernel::error::AppError::Conflict(m) => AppError::Conflict(m),
                platform_kernel::error::AppError::TooManyRequests(m) => {
                    AppError::TooManyRequests(m)
                }
                platform_kernel::error::AppError::Db(err) => AppError::Db(err),
            })
        })?;
    Ok(Json(output))
}

struct ApiError(AppError);

impl From<AppError> for ApiError {
    fn from(value: AppError) -> Self {
        ApiError(value)
    }
}

impl axum::response::IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let status = match &self.0 {
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            AppError::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let body = Json(ErrorBody {
            error: self.0.to_string(),
        });
        (status, body).into_response()
    }
}
