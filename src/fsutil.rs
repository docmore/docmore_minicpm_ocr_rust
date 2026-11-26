//! Filesystem helpers matching Python's text-mode newline behavior.
//!
//! `Path.write_text` on Windows opens in text mode with `newline=None`, which
//! translates every `\n` to `\r\n`. Output parity therefore requires the same
//! translation here; on other platforms the text is written unchanged.

use std::path::Path;

use crate::error::Result;

/// Write UTF-8 text the way `Path.write_text` does on the current platform.
pub fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let translated;
    let bytes = if cfg!(windows) {
        translated = text.replace('\n', "\r\n");
        translated.as_bytes()
    } else {
        text.as_bytes()
    };
    std::fs::write(path, bytes)?;
    Ok(())
}
