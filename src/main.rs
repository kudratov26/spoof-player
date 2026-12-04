use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use spoof_player::config::{default_config_path, write_template, Config};
use spoof_player::model::{HealthResponse, Provider, ProviderFilter, SearchResponse, StreamInfo};
use spoof_player::service::MusicService;
use spoof_player::web;

#[derive(Debug, Parser)]
#[command(
    name = "spoof",
    version,
    about = "Search and preview music; official APIs plus no-auth previews",
    long_about = "spoof searches Spotify/SoundCloud when configured, plus no-auth Apple/Deezer previews and local lawful audio. It does not scrape players, bypass DRM, or download full tracks."
)]
struct Cli {
    /// Path to config.toml (defaults to the OS config directory).
    #[arg(long, global = true, env = "SPOOF_CONFIG", value_name = "PATH")]
    config: Option<PathBuf>,

    /// Print machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Search tracks across platforms.
    Search {
        /// Words to search for (no quotes required).
        #[arg(required = true, num_args = 1.., value_name = "QUERY")]
        query: Vec<String>,

        /// Platform to search.
        #[arg(short, long, value_enum, default_value = "all")]
        provider: ProviderArg,

        /// Maximum number of results.
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },

    /// Resolve a playable URL for one track.
    Stream {
        /// Platform that owns the track id.
        #[arg(value_enum)]
        provider: ProviderArg,

        /// Platform-specific track id.
        id: String,
    },

    /// Run the local or shared web UI.
    Serve {
        /// Interface to bind. Use 0.0.0.0 for hosted mode (put HTTPS + auth in front).
        #[arg(long)]
        host: Option<String>,

        /// TCP port to bind.
        #[arg(short, long)]
        port: Option<u16>,

        /// Shared-server token. API requests require `Authorization: Bearer <token>`.
        #[arg(long, env = "SPOOF_AUTH_TOKEN")]
        auth_token: Option<String>,

        /// Per-key requests/minute. 0 disables rate limiting.
        #[arg(long, env = "SPOOF_RATE_LIMIT_PER_MINUTE")]
        rate_limit_per_minute: Option<u64>,

        /// Open the UI in the default browser.
        #[arg(long)]
        open: bool,
    },

    /// Inspect or create the configuration file.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },

    /// Show provider configuration status.
    Providers,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Write a commented config template.
    Init {
        /// Overwrite an existing file.
        #[arg(long)]
        force: bool,
    },
    /// Print the effective config with secrets redacted.
    Show,
    /// Print the config file path.
    Path,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProviderArg {
    All,
    Spotify,
    Soundcloud,
    Apple,
    Deezer,
    Local,
}

impl From<ProviderArg> for ProviderFilter {
    fn from(value: ProviderArg) -> Self {
        match value {
            ProviderArg::All => ProviderFilter::All,
            ProviderArg::Spotify => ProviderFilter::Spotify,
            ProviderArg::Soundcloud => ProviderFilter::SoundCloud,
            ProviderArg::Apple => ProviderFilter::Apple,
            ProviderArg::Deezer => ProviderFilter::Deezer,
            ProviderArg::Local => ProviderFilter::Local,
        }
    }
}

impl ProviderArg {
    fn as_provider(self) -> anyhow::Result<Provider> {
        match self {
            ProviderArg::Spotify => Ok(Provider::Spotify),
            ProviderArg::Soundcloud => Ok(Provider::SoundCloud),
            ProviderArg::Apple => Ok(Provider::Apple),
            ProviderArg::Deezer => Ok(Provider::Deezer),
            ProviderArg::Local => Ok(Provider::Local),
            ProviderArg::All => {
                anyhow::bail!("--provider all is only valid for search; choose a concrete provider")
            }
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    init_tracing();

    let Some(command) = cli.command else {
        let mut command = Cli::command();
        command.print_help()?;
        println!();
        return Ok(());
    };

    // Config management does not require provider credentials.
    let command = match command {
        Command::Config { command } => {
            return handle_config(cli.config.as_deref(), command);
        }
        command => command,
    };

    let config = Config::load(cli.config.as_deref())?;
    let service = MusicService::new(config)?;

    match command {
        Command::Search {
            query,
            provider,
            limit,
        } => {
            let query = query.join(" ");
            let response = service
                .search(&query, provider.into(), limit)
                .await
                .context("search failed")?;
            if cli.json {
                print_json(&response)?;
            } else {
                print_search(&response);
            }
        }

        Command::Stream { provider, id } => {
            let provider = provider.as_provider()?;
            let stream = service
                .stream(provider, &id)
                .await
                .context("stream resolution failed")?;
            if cli.json {
                print_json(&stream)?;
            } else {
                print_stream(&stream);
            }
        }

        Command::Serve {
            host,
            port,
            auth_token,
            rate_limit_per_minute,
            open,
        } => {
            let host = host.unwrap_or_else(|| service.config.host.clone());
            let port = port.unwrap_or(service.config.port);
            let auth_token = auth_token.or_else(|| service.config.auth_token.clone());
            let rate_limit_per_minute =
                rate_limit_per_minute.unwrap_or(service.config.rate_limit_per_minute);
            let address: SocketAddr = format!("{host}:{port}")
                .parse()
                .with_context(|| format!("invalid listen address {host}:{port}"))?;
            if open {
                open_browser(&format!("http://{address}"));
            }
            web::serve(service, address, auth_token, rate_limit_per_minute).await?;
        }

        Command::Providers => {
            let health = service.health();
            if cli.json {
                print_json(&health)?;
            } else {
                print_providers(&health);
            }
        }

        Command::Config { .. } => unreachable!("config command handled above"),
    }

    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("spoof_player=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn handle_config(explicit: Option<&Path>, command: ConfigCommand) -> anyhow::Result<()> {
    match command {
        ConfigCommand::Init { force } => {
            let path = explicit
                .map(Path::to_path_buf)
                .unwrap_or_else(default_config_path);
            let written = write_template(&path, force)?;
            println!("Wrote {}", written.display());
            println!("Edit it to add credentials, then run `spoof providers`.");
        }
        ConfigCommand::Show => {
            let config = Config::load(explicit)?;
            print!("{}", config.redacted_toml()?);
        }
        ConfigCommand::Path => {
            let path = explicit
                .map(Path::to_path_buf)
                .unwrap_or_else(default_config_path);
            println!("{}", path.display());
        }
    }
    Ok(())
}

fn print_json<T: serde::Serialize>(value: &T) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_search(response: &SearchResponse) {
    println!("Search: {}", response.query);
    for warning in &response.warnings {
        eprintln!("warning: {warning}");
    }

    if response.results.is_empty() {
        println!("No results.");
        if response.warnings.is_empty() {
            println!("Check your credentials with `spoof providers`.");
        }
        return;
    }

    for (index, track) in response.results.iter().enumerate() {
        let album = track
            .album
            .as_deref()
            .map(|album| format!(" · {album}"))
            .unwrap_or_default();
        println!(
            "{:>2}. [{}] {} — {}{}",
            index + 1,
            track.provider.display_name(),
            track.title,
            track.artist,
            album
        );
        println!(
            "    {} · id: {} · {}",
            track.duration_label(),
            track.id,
            if track.streamable {
                "preview/stream available"
            } else {
                "metadata only"
            }
        );
    }

    let counts = response
        .counts
        .iter()
        .map(|(provider, count)| format!("{provider}: {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    if !counts.is_empty() {
        println!("\n{counts}");
    }
}

fn print_stream(stream: &StreamInfo) {
    println!("{}", stream.url);
    eprintln!(
        "{} · {} · {}",
        stream.provider.display_name(),
        stream.kind.as_str(),
        stream.track_id
    );
    if let Some(note) = &stream.note {
        eprintln!("note: {note}");
    }
}

fn print_providers(health: &HealthResponse) {
    println!("status: {}", health.status);
    for (name, status) in &health.providers {
        println!(
            "{:<12} {:<14} {}",
            name,
            if status.configured {
                "configured"
            } else {
                "not configured"
            },
            status.detail
        );
    }
}

#[cfg(target_os = "windows")]
fn open_browser(url: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

#[cfg(target_os = "macos")]
fn open_browser(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}
