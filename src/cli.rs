//! `docmore-minicpm-ocr` command-line interface (thin wrapper over convert).

use std::path::PathBuf;

use clap::{ArgAction, Parser};

use crate::api::convert;
use crate::error::ErrorKind;

fn parse_output_format(value: &str) -> Result<String, String> {
    let normalized = value.to_ascii_lowercase();
    if normalized == "default" || normalized == "docling" {
        Ok(normalized)
    } else {
        Err(format!(
            "invalid value '{value}' for '--format <OUTPUT_FORMAT>': \
             invalid choice: '{value}'. (choose from default, docling)"
        ))
    }
}

/// Convert documents (PDF/images) to Markdown/HTML via MiniCPM-OCR.
#[derive(Debug, Parser)]
#[command(name = "docmore-minicpm-ocr", version, about)]
struct Cli {
    /// A PDF/image file or a directory of them.
    #[arg(value_name = "INPUT_PATH")]
    input_path: PathBuf,

    /// Output directory (created if missing).
    #[arg(value_name = "OUTPUT_PATH")]
    output_path: PathBuf,

    /// Page range for PDFs (1-based, e.g., '1-5,7,9-12').
    #[arg(long = "page-range")]
    page_range: Option<String>,

    /// Maximum number of output tokens per page.
    #[arg(long = "max-output-tokens")]
    max_output_tokens: Option<u32>,

    /// Maximum number of parallel inference workers.
    #[arg(long = "max-workers")]
    max_workers: Option<usize>,

    /// Maximum number of retries per request.
    #[arg(long = "max-retries")]
    max_retries: Option<u32>,

    /// Save HTML output files.
    #[arg(long = "save-html", action = ArgAction::SetTrue, overrides_with = "no_html")]
    save_html: bool,

    /// Do not save HTML output files.
    #[arg(long = "no-html", action = ArgAction::SetTrue, overrides_with = "save_html")]
    no_html: bool,

    /// Save the structured JSON output (pages + reading-order blocks).
    #[arg(long = "save-json", action = ArgAction::SetTrue, overrides_with = "no_json")]
    save_json: bool,

    /// Do not save the structured JSON output.
    #[arg(long = "no-json", action = ArgAction::SetTrue, overrides_with = "save_json")]
    no_json: bool,

    /// Number of pages to process in a batch.
    #[arg(long = "batch-size")]
    batch_size: Option<usize>,

    /// Insert page separators in the merged Markdown.
    #[arg(
        long = "paginate-output",
        alias = "paginate_output",
        action = ArgAction::SetTrue
    )]
    paginate_output: bool,

    /// Output format: 'default' (markdown+html+json), 'docling' (docling JSON+markdown).
    #[arg(long = "format", value_name = "OUTPUT_FORMAT", default_value = "default", value_parser = parse_output_format)]
    output_format: String,
}

fn usage_error(message: &str) -> ! {
    eprintln!(
        "Usage: docmore-minicpm-ocr [OPTIONS] INPUT_PATH OUTPUT_PATH\n\
         Try 'docmore-minicpm-ocr --help' for help.\n\n\
         Error: {message}"
    );
    std::process::exit(2)
}

/// CLI entry point.
pub fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            std::process::exit(2);
        }
    };
    if !cli.input_path.exists() {
        usage_error(&format!(
            "Invalid value for 'INPUT_PATH': Path '{}' does not exist.",
            cli.input_path.display()
        ));
    }

    println!("MiniCPM-OCR CLI - Starting OCR processing");
    println!("Input: {}", cli.input_path.display());
    println!("Output: {}", cli.output_path.display());

    let save_html = !cli.no_html;
    let save_json = !cli.no_json;
    let result = convert(
        &cli.input_path,
        &cli.output_path,
        cli.page_range.as_deref(),
        cli.max_output_tokens,
        cli.max_workers,
        cli.max_retries,
        save_html,
        save_json,
        cli.batch_size,
        cli.paginate_output,
        &cli.output_format,
        None,
        &|message| println!("{message}"),
    );
    match result {
        Ok(_) => {}
        Err(err) if err.kind == ErrorKind::Value => usage_error(&err.to_string()),
        Err(err) => {
            eprintln!("Error: {err}");
            std::process::exit(1);
        }
    }

    println!(
        "\nProcessing complete. Results saved to: {}",
        cli.output_path.display()
    );
}
