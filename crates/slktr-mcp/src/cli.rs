//! Startup options, matching `slktr-cli`.

use clap::Parser;
use std::path::PathBuf;

/// Blank values count as unset. Flags beat environment variables.
#[derive(Parser)]
#[command(
    name = "slktr-mcp",
    version,
    about = "MCP server for SLKTR; started by an MCP client, which talks to it over stdio"
)]
pub struct Cli {
    /// Library database [default: the app's library.db]
    #[arg(long, value_name = "PATH", env = "SLKTR_DB_PATH")]
    pub db: Option<PathBuf>,
    /// Local socket of the running app
    #[arg(long, value_name = "NAME_OR_PATH", env = "SLKTR_IPC_ENDPOINT")]
    pub endpoint: Option<String>,
    /// Connect over TCP instead of the local socket
    #[arg(long, value_name = "IP:PORT", env = "SLKTR_IPC_TCP")]
    pub tcp: Option<String>,
    /// Shared secret for TCP; prefer the environment variable, arguments are visible to others
    #[arg(
        long,
        value_name = "SECRET",
        env = "SLKTR_IPC_TOKEN",
        hide_env_values = true
    )]
    pub token: Option<String>,
    /// Do not tell the running app about library changes
    #[arg(long)]
    pub no_reload: bool,
}
