//! Command-line setup for YouTube Music sessions.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The `browser` command reads headers from piped input to avoid terminal echo.
// The `oauth` command guides device sign-in. Both save the resulting session.

use std::{
    env,
    io::{self, IsTerminal, Read},
    process::ExitCode,
};
use ytmusicapi::{Error, OAuthCredentials, Result, setup};

const USAGE: &str = "ytmusicapi browser [browser.json] < headers.txt\n\
ytmusicapi oauth [oauth.json]  (YTM_CLIENT_ID, YTM_CLIENT_SECRET)\n\
ytmusicapi --version";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            match e {
                Error::Invalid(USAGE) => eprintln!("{USAGE}"),
                _ => eprintln!("{e}"),
            }
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    let output = args.next();
    if args.next().is_some() {
        return Err(Error::Invalid(USAGE));
    }
    if matches!(command.to_str(), Some("browser" | "oauth"))
        && output
            .as_deref()
            .is_some_and(|arg| arg == "-h" || arg == "--help")
    {
        println!("{USAGE}");
        return Ok(());
    }
    match command.to_str() {
        Some("browser") => {
            if io::stdin().is_terminal() {
                return Err(Error::Invalid(
                    "pipe headers to stdin to avoid displaying credentials",
                ));
            }
            let mut raw = String::new();
            const LIMIT: u64 = 1024 * 1024;
            io::stdin().take(LIMIT + 1).read_to_string(&mut raw)?;
            if raw.len() as u64 > LIMIT {
                return Err(Error::Invalid("browser headers exceed 1 MiB"));
            }
            setup(&raw)?
                .save(output.unwrap_or_else(|| "browser.json".into()))
                .await?;
        }
        Some("oauth") => {
            let id = env::var("YTM_CLIENT_ID").map_err(|_| Error::Invalid("YTM_CLIENT_ID"))?;
            let secret =
                env::var("YTM_CLIENT_SECRET").map_err(|_| Error::Invalid("YTM_CLIENT_SECRET"))?;
            let creds = OAuthCredentials::new(&id, &secret)?;
            let code = creds.get_code().await?;
            eprintln!(
                "Open {} and enter {}",
                code.verification_url, code.user_code
            );
            creds
                .setup_oauth(code)
                .await?
                .save(output.unwrap_or_else(|| "oauth.json".into()))
                .await?;
        }
        Some("--version" | "-V") if output.is_none() => {
            println!("ytmusicapi {}", env!("CARGO_PKG_VERSION"))
        }
        Some("--help" | "-h") if output.is_none() => println!("{USAGE}"),
        _ => return Err(Error::Invalid(USAGE)),
    }
    Ok(())
}
