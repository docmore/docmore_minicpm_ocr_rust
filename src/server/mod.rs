//! HTTP service (FastAPI-compatible routes and response shapes).

pub mod config;
pub mod images;
pub mod parse;
pub mod pyjson;
pub mod router;
pub mod schemas;

pub use parse::build_parse_result;
pub use router::{create_app, serve, unix_now};
