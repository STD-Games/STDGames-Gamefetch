//! The `gamefetch` binary: argument parsing, logging and dispatch to [`gamefetch::commands`].

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use gamefetch::admin::{AdminConfig, AdminKey};
use gamefetch::{Library, commands};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The library folder; needed by every command but `admin-key`.
    #[arg(long, short = 'L', env = "GAMEFETCH_LIBRARY")]
    library: Option<PathBuf>,
    /// Log every chunk request.
    #[arg(long, short)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Publish an installed game folder as the game's latest version.
    Publish {
        /// The game's id, e.g. `repo`.
        #[arg(long)]
        game: String,
        /// A label for this version, e.g. a date or the store's build id.
        #[arg(long)]
        version: String,
        /// Threads hashing and compressing.
        #[arg(long, default_value_t = 4)]
        threads: usize,
        /// The installed game.
        dir: PathBuf,
    },
    /// List the published games and their versions.
    List,
    /// Drop old versions and delete what no kept version uses.
    Gc {
        /// Versions kept per game.
        #[arg(long, default_value_t = 2)]
        keep: usize,
    },
    /// Manage download tokens.
    Token {
        #[command(subcommand)]
        command: TokenCommand,
    },
    /// Serve the library over HTTP; put a TLS proxy in front for the internet.
    Serve {
        /// Address to listen on.
        #[arg(long, env = "GAMEFETCH_LISTEN", default_value = "0.0.0.0:8080")]
        listen: String,
        /// Threads answering requests.
        #[arg(long, default_value_t = 32)]
        threads: usize,
        /// Turns on the admin API under `/admin/`; at least 32 characters.
        /// Prefer the env variable: a flag shows in `ps`.
        #[arg(long, env = "GAMEFETCH_ADMIN_KEY", hide_env_values = true)]
        admin_key: Option<String>,
        /// The import dir: folders to publish from the admin API, and browser uploads.
        #[arg(long, env = "GAMEFETCH_IMPORT")]
        import: Option<PathBuf>,
        /// The origin browsers upload from, e.g. `https://admin.example.org`.
        #[arg(long, env = "GAMEFETCH_ADMIN_ORIGIN")]
        admin_origin: Option<String>,
    },
    /// Print a fresh admin key for `GAMEFETCH_ADMIN_KEY`.
    AdminKey,
}

#[derive(Debug, Subcommand)]
enum TokenCommand {
    /// Create a user and print its token, shown only once.
    Add {
        /// The user's name.
        #[arg(long)]
        name: String,
        /// Games it may download, comma-separated; `*` for all.
        #[arg(long, value_delimiter = ',', default_value = "*")]
        games: Vec<String>,
    },
    /// Remove a user; its token stops working within seconds.
    Remove {
        /// The user's name.
        #[arg(long)]
        name: String,
    },
    /// List users and their games.
    List,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let level = if cli.verbose {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level)
        .init();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<()> {
    let out = &mut std::io::stdout().lock();
    if matches!(cli.command, Command::AdminKey) {
        return commands::admin_key(out).context("making an admin key");
    }
    let library = cli
        .library
        .context("no library: pass -L/--library or set GAMEFETCH_LIBRARY")?;
    let lib = Library::open(&library).context("opening the library")?;
    match cli.command {
        Command::Publish {
            game,
            version,
            threads,
            dir,
        } => commands::publish(&lib, &game, &version, &dir, threads, out)
            .with_context(|| format!("publishing {game} {version}"))?,
        Command::List => commands::list(&lib, out).context("listing games")?,
        Command::Gc { keep } => commands::gc(&lib, keep, out).context("collecting garbage")?,
        Command::Token { command } => match command {
            TokenCommand::Add { name, games } => commands::token_add(&lib, &name, games, out)
                .with_context(|| format!("adding user {name:?}"))?,
            TokenCommand::Remove { name } => commands::token_remove(&lib, &name)
                .with_context(|| format!("removing user {name:?}"))?,
            TokenCommand::List => commands::token_list(&lib, out).context("listing users")?,
        },
        Command::Serve {
            listen,
            threads,
            admin_key,
            import,
            admin_origin,
        } => {
            // An empty key, as compose writes for an unset variable, means off.
            let admin = admin_key
                .filter(|k| !k.is_empty())
                .map(|key| -> anyhow::Result<_> {
                    Ok(AdminConfig {
                        key: AdminKey::new(key).context("reading GAMEFETCH_ADMIN_KEY")?,
                        import,
                        origin: admin_origin,
                    })
                })
                .transpose()?;
            commands::serve(lib, &listen, threads, admin).context("serving")?;
        }
        // Answered above, without a library.
        Command::AdminKey => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::Cli;

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }
}
