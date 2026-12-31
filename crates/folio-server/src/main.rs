//! `folio-server`: rooms for folios in a folder, or for those of another program.

use std::{
    env, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand, ValueEnum};
use folio_room::Role;
use folio_server::{Folder, Remote, Server, Times};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::{net::TcpListener, runtime, signal};

/// The secret that this server and its host know.
const SECRET: &str = "FOLIO_SERVER_SECRET";

/// Rooms in which several people work on one folio.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    what: What,
}

#[derive(Subcommand)]
enum What {
    /// Opens the folios in a folder to the people who were invited.
    Serve {
        folder: PathBuf,
        /// Where it listens. Put a proxy with a certificate in front of it to reach it from
        /// elsewhere.
        #[arg(long, default_value = "127.0.0.1:4873")]
        listen: String,
    },
    /// Gives somebody a link to a folio in the folder.
    Invite {
        folder: PathBuf,
        /// The folio, from the folder on: `Deals/Alder.folio`.
        folio: String,
        /// Whose name others see.
        name: String,
        #[arg(long, value_enum, default_value = "edit")]
        role: Kind,
        /// Where they reach the server, such as `https://folio.example.com`.
        #[arg(long, default_value = "http://127.0.0.1:4873")]
        address: String,
    },
    /// Opens the folios that another program has, such as SynckHub. The secret that both know
    /// is in the environment, in `FOLIO_SERVER_SECRET`.
    Host {
        /// Where the program answers.
        address: String,
        #[arg(long, default_value = "0.0.0.0:4873")]
        listen: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    View,
    Comment,
    Suggest,
    Edit,
}

fn main() -> ExitCode {
    let done = match Args::parse().what {
        What::Serve { folder, listen } => serve_folder(&folder, &listen),
        What::Invite {
            folder,
            folio,
            name,
            role,
            address,
        } => invite(&folder, &folio, &name, role, &address),
        What::Host { address, listen } => match env::var(SECRET) {
            Ok(secret) if !secret.is_empty() => {
                // Another version of the folio for its history only when people pause.
                let times = Times::default();
                serve(Server::new(Remote::new(&address, secret), times), &listen)
            }
            _ => Err(io::Error::other(format!("{SECRET} has no secret"))),
        },
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn invite(folder: &Path, folio: &str, name: &str, role: Kind, address: &str) -> io::Result<()> {
    let role = match role {
        Kind::View => Role::View,
        Kind::Comment => Role::Comment,
        Kind::Suggest => Role::Suggest,
        Kind::Edit => Role::Edit,
    };
    let key = Folder::invite(folder, folio, name, role)?;
    let encode = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
    let (server, folio) = (encode(address), encode(folio));
    println!("folio://join?server={server}&room={folio}&ticket={key}");
    Ok(())
}

fn serve_folder(folder: &Path, listen: &str) -> io::Result<()> {
    serve(Server::new(Folder::open(folder)?, Times::default()), listen)
}

fn serve(server: Server, listen: &str) -> io::Result<()> {
    let mut runtime = runtime::Builder::new_multi_thread();
    // By itself it takes 512 threads when many come at the same moment, and the rooms need them.
    let runtime = runtime.enable_all().max_blocking_threads(64).build()?;
    runtime.block_on(async {
        let listener = TcpListener::bind(listen).await?;
        println!("listening on {}", listener.local_addr()?);
        server.serve(listener, stop()).await
    })
}

/// When somebody wants the server to end.
async fn stop() {
    #[cfg(unix)]
    let ended = async {
        let kind = signal::unix::SignalKind::terminate();
        match signal::unix::signal(kind) {
            Ok(mut ended) => _ = ended.recv().await,
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let ended = std::future::pending::<()>();
    tokio::select! {
        _ = signal::ctrl_c() => {}
        () = ended => {}
    }
}
