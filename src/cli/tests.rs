use super::*;

fn parse_all(args: &[&str]) -> Result<Cli, CliError> {
    parse(args.iter().map(|s| s.to_string()))
}

#[test]
fn no_arguments_gives_defaults() {
    assert_eq!(parse_all(&[]).unwrap(), Cli::default());
}

#[test]
fn all_flags_are_parsed() {
    let cli = parse_all(&[
        "--mock",
        "--portable",
        "--token-file",
        "/tmp/t.json",
        "--screenshot",
        "/tmp/s.png",
    ])
    .unwrap();
    assert_eq!(
        cli,
        Cli {
            mock: true,
            portable: true,
            token_file: Some("/tmp/t.json".into()),
            screenshot: Some("/tmp/s.png".into()),
        }
    );
}

#[test]
fn missing_value_and_unknown_flag_are_errors() {
    assert_eq!(
        parse_all(&["--token-file"]),
        Err(CliError::MissingValue("--token-file"))
    );
    assert_eq!(
        parse_all(&["--screenshot"]),
        Err(CliError::MissingValue("--screenshot"))
    );
    assert_eq!(
        parse_all(&["--nope"]),
        Err(CliError::UnknownFlag("--nope".into()))
    );
}

#[test]
fn help_is_reported_as_its_own_outcome() {
    assert_eq!(parse_all(&["-h"]), Err(CliError::Help));
    assert_eq!(parse_all(&["--mock", "--help"]), Err(CliError::Help));
}
