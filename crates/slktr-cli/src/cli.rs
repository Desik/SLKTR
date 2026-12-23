//! The command line grammar.

use clap::{Args, Parser, Subcommand, ValueEnum};
use slktr_ipc::protocol::DeckId;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "slktr-cli",
    version,
    about = "Control SLKTR and its music library from the command line",
    after_help = "Exit codes: 0 success, 1 error, 2 usage, 3 SLKTR is not running \
                  (or is still starting), 4 SLKTR refused the command or timed out."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

/// Blank values count as unset, as they do in the app.
#[derive(Args)]
pub struct Global {
    /// Print one JSON document instead of text
    #[arg(long, global = true)]
    pub json: bool,
    /// Library database [default: the app's library.db]
    #[arg(long, global = true, value_name = "PATH", env = "SLKTR_DB_PATH")]
    pub db: Option<PathBuf>,
    /// Local socket of the running app
    #[arg(
        long,
        global = true,
        value_name = "NAME_OR_PATH",
        env = "SLKTR_IPC_ENDPOINT"
    )]
    pub endpoint: Option<String>,
    /// Connect over TCP instead of the local socket
    #[arg(long, global = true, value_name = "IP:PORT", env = "SLKTR_IPC_TCP")]
    pub tcp: Option<String>,
    /// Shared secret for TCP; prefer the environment variable, arguments are visible to others
    #[arg(
        long,
        global = true,
        value_name = "SECRET",
        env = "SLKTR_IPC_TOKEN",
        hide_env_values = true
    )]
    pub token: Option<String>,
    /// Do not tell the running app about library changes
    #[arg(long, global = true)]
    pub no_reload: bool,
}

impl std::fmt::Debug for Global {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Global")
            .field("json", &self.json)
            .field("db", &self.db)
            .field("endpoint", &self.endpoint)
            .field("tcp", &self.tcp)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("no_reload", &self.no_reload)
            .finish()
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check that SLKTR is running
    Ping,
    /// Show the app and both decks
    Status,
    /// Make the app re-read its library
    Reload,
    /// Control one deck of the running app
    #[command(subcommand)]
    Deck(DeckCommand),
    /// Scan, analyze, search and tag the library; works without the app
    #[command(subcommand)]
    Library(LibraryCommand),
    /// Show static crates
    #[command(subcommand)]
    Crates(CratesCommand),
    /// Show rule-based crates and what they match
    #[command(subcommand)]
    SmartCrates(SmartCratesCommand),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Deck {
    A,
    B,
}

impl From<Deck> for DeckId {
    fn from(deck: Deck) -> Self {
        match deck {
            Deck::A => Self::A,
            Deck::B => Self::B,
        }
    }
}

#[derive(Args, Clone, Copy, Debug)]
pub struct DeckArg {
    #[arg(ignore_case = true)]
    pub deck: Deck,
}

#[derive(Debug, Subcommand)]
pub enum DeckCommand {
    /// Show one deck
    Status(DeckArg),
    /// Load a track, paused
    Load {
        #[arg(ignore_case = true)]
        deck: Deck,
        /// Audio file or library path key
        track: String,
    },
    Play(DeckArg),
    Pause(DeckArg),
    /// Play if paused, pause if playing
    Toggle(DeckArg),
    /// Jump to the stored cue point
    Cue(DeckArg),
    /// Jump by beats; negative goes back
    Jump {
        #[arg(ignore_case = true)]
        deck: Deck,
        #[arg(allow_negative_numbers = true, value_parser = nonzero_beats)]
        beats: i32,
    },
    /// Copy a deck's track, position and play state onto the other deck
    Double {
        #[arg(ignore_case = true)]
        from: Deck,
        /// [default: the other deck]
        #[arg(ignore_case = true)]
        to: Option<Deck>,
    },
}

fn nonzero_beats(text: &str) -> Result<i32, String> {
    match text.parse::<i32>() {
        Ok(0) => Err("beats must not be 0".into()),
        Ok(beats) => Ok(beats),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Debug, Subcommand)]
pub enum LibraryCommand {
    /// Add folders and audio files to the library
    Scan {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Detect tempo, key and beat grid
    ///
    /// Without tracks, only those that were never analyzed or whose file changed are done.
    Analyze(AnalyzeArgs),
    /// Find tracks; all conditions must match
    Search(SearchArgs),
    /// Edit genre, riddim and tags; an empty value clears a field
    Tag(TagArgs),
}

#[derive(Args, Debug)]
pub struct AnalyzeArgs {
    /// Analyze the whole library again; replaces beat grids corrected by hand
    #[arg(long, conflicts_with_all = ["missing_only", "tracks"])]
    pub all: bool,
    /// Skip tracks that already have a current analysis
    #[arg(long)]
    pub missing_only: bool,
    /// Stop after this many tracks were analyzed; failures do not count
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
    /// Audio files or library path keys; these are analyzed again unless --missing-only is given
    pub tracks: Vec<String>,
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    /// Words to find in title, artist, genre, riddim, tags or file name
    pub query: Option<String>,
    #[arg(long, value_name = "BPM")]
    pub bpm_min: Option<f64>,
    #[arg(long, value_name = "BPM")]
    pub bpm_max: Option<f64>,
    /// Am, 8A or 1m
    #[arg(long)]
    pub key: Option<String>,
    /// Also accept keys that mix with --key
    #[arg(long, requires = "key")]
    pub harmonic: bool,
    /// Part of the genre
    #[arg(long)]
    pub genre: Option<String>,
    /// Part of the riddim name
    #[arg(long)]
    pub riddim: Option<String>,
    /// Exact tag; repeat to require several
    #[arg(long = "tag", value_name = "TAG")]
    pub tags: Vec<String>,
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("edit").required(true).multiple(true)
    .args(["genre", "riddim", "add_tags", "remove_tags", "set_tags"]))]
pub struct TagArgs {
    /// Audio file or library path key
    pub track: String,
    #[arg(long)]
    pub genre: Option<String>,
    #[arg(long)]
    pub riddim: Option<String>,
    #[arg(long = "add-tag", value_name = "TAG")]
    pub add_tags: Vec<String>,
    #[arg(long = "remove-tag", value_name = "TAG")]
    pub remove_tags: Vec<String>,
    /// Replace all tags; comma separated
    #[arg(long, value_name = "T1,T2", conflicts_with_all = ["add_tags", "remove_tags"])]
    pub set_tags: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CratesCommand {
    List,
    Show {
        /// Crate name, or its number in `crates list`
        #[arg(value_name = "NAME_OR_NUMBER")]
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SmartCratesCommand {
    List,
    /// List the tracks a Smart Crate matches
    Eval {
        #[arg(value_name = "NAME_OR_ID")]
        name: String,
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        limit: Option<u32>,
    },
}

#[cfg(test)]
mod tests {
    #[test]
    fn grammar_is_valid() {
        use clap::CommandFactory;
        super::Cli::command().debug_assert();
    }
}
