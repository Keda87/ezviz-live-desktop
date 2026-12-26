//! Command-line flags. Hand-rolled: five flags do not justify a dependency.
#![forbid(unsafe_code)]

use std::fmt;
use std::path::PathBuf;

pub const USAGE: &str = "\
Usage: ezviz-live [OPTIONS]

Options:
  --mock               Use the scripted mock backend and a test-pattern video
                       instead of the EZVIZ cloud
  --portable           Keep all data in ezviz-live-data/ next to the executable
  --token-file PATH    Read and write the token at PATH
  --screenshot PATH    Render a few frames, save a PNG to PATH and exit
  -h, --help           Print this help";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub mock: bool,
    pub portable: bool,
    pub token_file: Option<PathBuf>,
    pub screenshot: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliError {
    Help,
    UnknownFlag(String),
    MissingValue(&'static str),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::Help => f.write_str("help requested"),
            CliError::UnknownFlag(flag) => write!(f, "unknown argument: {flag}"),
            CliError::MissingValue(flag) => write!(f, "{flag} needs a value"),
        }
    }
}

impl std::error::Error for CliError {}

/// Parses the arguments after the program name.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, CliError> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mock" => cli.mock = true,
            "--portable" => cli.portable = true,
            "--token-file" => {
                cli.token_file = Some(
                    args.next()
                        .ok_or(CliError::MissingValue("--token-file"))?
                        .into(),
                );
            }
            "--screenshot" => {
                cli.screenshot = Some(
                    args.next()
                        .ok_or(CliError::MissingValue("--screenshot"))?
                        .into(),
                );
            }
            "-h" | "--help" => return Err(CliError::Help),
            _ => return Err(CliError::UnknownFlag(arg)),
        }
    }
    Ok(cli)
}

#[cfg(test)]
mod tests;
