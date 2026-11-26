use clap::Parser;

use docmore_minicpm_ocr::server::serve;
use docmore_minicpm_ocr::settings::ServeSettings;

/// Serve the MiniCPM-OCR OpenAI-compatible API.
#[derive(Debug, Parser)]
#[command(name = "docmore-minicpm-ocr-serve", version, about)]
struct ServeCli {
    /// Bind address (default from settings).
    #[arg(long)]
    host: Option<String>,

    /// Bind port (default from settings).
    #[arg(long)]
    port: Option<u16>,

    /// Enable Bearer auth (repeatable; empty = open).
    #[arg(long = "api-key")]
    api_keys: Vec<String>,

    /// Max concurrent /parse requests inside the pipeline.
    #[arg(long = "max-concurrent")]
    max_concurrent: Option<usize>,
}

#[tokio::main]
async fn main() {
    let cli = ServeCli::parse();
    let mut settings = ServeSettings::from_env();
    if let Some(host) = cli.host {
        settings.host = host;
    }
    if let Some(port) = cli.port {
        settings.port = port;
    }
    if !cli.api_keys.is_empty() {
        settings.api_keys = cli.api_keys;
    }
    if let Some(max_concurrent) = cli.max_concurrent {
        settings.max_concurrent = max_concurrent;
    }
    if let Err(err) = serve(settings).await {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}
