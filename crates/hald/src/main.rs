use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use hald::{AppState, Config, MIGRATOR, db, router};

#[derive(Parser)]
#[command(
    name = "hald",
    version,
    about = "HAL control plane: accounts, tokens, budgets, gateway"
)]
struct Cli {
    #[arg(long, env = "HALD_DATABASE_URL", global = true)]
    database_url: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the server (applies migrations first).
    Serve {
        #[arg(long, env = "HALD_LISTEN", default_value = "127.0.0.1:8787")]
        listen: String,
        #[arg(
            long,
            env = "HALD_UPSTREAM",
            default_value = "https://api.anthropic.com"
        )]
        upstream: String,
    },
    /// Apply database migrations.
    Migrate,
    /// Create the first admin, their team and a token (printed once).
    Bootstrap {
        #[arg(long)]
        email: String,
        #[arg(long, default_value = "admins")]
        team: String,
    },
}

/// Logs to stderr, plus OTel traces when OTEL_EXPORTER_OTLP_ENDPOINT is set
/// (findings/00 §9). Spans carry metadata only (ids, model, cost, status),
/// never prompts or outputs. The returned provider flushes on drop.
fn telemetry() -> Option<opentelemetry_sdk::trace::SdkTracerProvider> {
    use opentelemetry::trace::TracerProvider as _;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let filter = tracing_subscriber::EnvFilter::new(
        std::env::var("HALD_LOG").unwrap_or_else(|_| "hald=info".into()),
    );
    let provider = std::env::var_os("OTEL_EXPORTER_OTLP_ENDPOINT").and_then(|_| {
        let exporter = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .build()
            .map_err(|e| eprintln!("hald: OTel exporter disabled: {e}"))
            .ok()?;
        Some(
            opentelemetry_sdk::trace::SdkTracerProvider::builder()
                .with_batch_exporter(exporter)
                .with_resource(
                    opentelemetry_sdk::Resource::builder()
                        .with_service_name("hald")
                        .build(),
                )
                .build(),
        )
    });
    let otel = provider
        .as_ref()
        .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("hald")));
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .with(otel)
        .init();
    provider
}

#[tokio::main]
async fn main() -> Result<()> {
    let _otel = telemetry();
    let cli = Cli::parse();
    let url = cli
        .database_url
        .context("set HALD_DATABASE_URL (postgres://…)")?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(16)
        .connect(&url)
        .await
        .context("connecting to postgres")?;
    MIGRATOR.run(&pool).await.context("migrations")?;
    // The sealed teams' own database (findings/06 §5.6), ideally on its own
    // cluster with its own credentials.
    let sealed = match std::env::var("HALD_SEALED_DATABASE_URL") {
        Ok(u) => {
            let p = sqlx::postgres::PgPoolOptions::new()
                .max_connections(8)
                .connect(&u)
                .await
                .context("connecting to the sealed database")?;
            MIGRATOR
                .run(&p)
                .await
                .context("sealed database migrations")?;
            Some(p)
        }
        Err(_) => None,
    };
    match cli.cmd {
        Cmd::Migrate => println!("migrations applied"),
        Cmd::Bootstrap { email, team } => {
            let u = db::create_user(&pool, &email, "", "admin").await?;
            let t = match db::team_id(&pool, &team).await? {
                Some(t) => t,
                None => db::create_team(&pool, &team, None).await?,
            };
            db::add_member(&pool, u, t, "lead").await?;
            let tok = db::issue_token(&pool, u, t, "bootstrap", None).await?;
            println!("admin {email} in team {team}");
            println!("token (shown once): {}", tok.secret);
        }
        Cmd::Serve { listen, upstream } => {
            let upstream_key = std::env::var("HALD_UPSTREAM_KEY")
                .or_else(|_| std::env::var("ANTHROPIC_API_KEY"))
                .ok();
            if upstream_key.is_none() {
                tracing::warn!("no HALD_UPSTREAM_KEY: /v1/messages will return 503");
            }
            // Schedules and stuck runs, every 20 seconds.
            let sched_pool = pool.clone();
            let dreamer = hald::improve::Dreamer::from_env(&upstream, upstream_key.as_deref());
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(20));
                loop {
                    tick.tick().await;
                    match hald::jobs::schedule_due(&sched_pool, chrono::Utc::now()).await {
                        Ok(n) if n > 0 => tracing::info!(runs = n, "queued scheduled runs"),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("scheduler: {e}"),
                    }
                    // The nightly per-team dream (once per 20 h per team).
                    match hald::improve::dream_due(&sched_pool, dreamer.as_ref()).await {
                        Ok(n) if n > 0 => tracing::info!(proposals = n, "dream proposals opened"),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("dream: {e}"),
                    }
                    match hald::jobs::reap_stale(&sched_pool).await {
                        Ok(n) if n > 0 => {
                            tracing::warn!(runs = n, "reaped runs whose runner stopped responding")
                        }
                        Ok(_) => {}
                        Err(e) => tracing::warn!("reaper: {e}"),
                    }
                }
            });
            // Retention: drop transcripts past 30 days, hourly.
            let purge_pool = pool.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
                loop {
                    tick.tick().await;
                    match hald::db::purge_old_sessions(&purge_pool).await {
                        Ok(n) if n > 0 => tracing::info!(sessions = n, "purged old transcripts"),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("purge failed: {e}"),
                    }
                }
            });
            // Sealed teams dream inside their own database, rule-based only:
            // their transcripts don't go to an external model by default.
            if let Some(sp) = sealed.clone() {
                tokio::spawn(async move {
                    let mut tick = tokio::time::interval(std::time::Duration::from_secs(600));
                    loop {
                        tick.tick().await;
                        if let Err(e) = hald::improve::dream_due_in(&sp, None, true).await {
                            tracing::warn!("sealed dream: {e}");
                        }
                    }
                });
            }
            let mut state = AppState::new(
                pool,
                Config {
                    upstream,
                    upstream_key,
                },
            );
            state.sealed = sealed;
            let listener = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!("hald listening on {listen}");
            axum::serve(listener, router(state)).await?;
        }
    }
    Ok(())
}
