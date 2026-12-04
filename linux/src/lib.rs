//! YTray for Linux: isolated browser instance workbench.
//!
//! The crate is split so that the whole product core (instances, MCP, extension
//! handling, desktop control) can be built and tested without a display.

pub mod autostart;
pub mod browser_host;
pub mod bundled;
pub mod cdp;
pub mod desktop;
pub mod engine;
pub mod error;
pub mod extensions;
#[cfg(feature = "gpui")]
pub mod gpui_ui;
pub mod launcher;
pub mod logging;
pub mod mcp;
pub mod models;
pub mod paths;
pub mod proxy_auth;
pub mod runtime;
pub mod screenshot;
pub mod state;
pub mod update;

pub const APP_ID: &str = "io.yaklang.ytray";
pub const MCP_PORT: u16 = 19_222;
pub const MCP_ENDPOINT: &str = "http://127.0.0.1:19222/mcp";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub use error::{Result, YTrayError};
