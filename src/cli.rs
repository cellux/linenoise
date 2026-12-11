//! Command-line argument parsing and input path resolution.

use std::path::PathBuf;

use crate::error::{Error, Result};

/// Usage diagnostic shared by every argument error.
pub const USAGE: &str = "usage: lnc [-o OUTPUTFILE] <input>\n       lnc [-w|--watch] <input>";

const WATCH_OUTPUT_CONFLICT: &str = "option '-o' cannot be combined with -w/--watch";

/// A parsed command line: one input path, an optional explicit output path, and
/// whether watch mode was requested.
///
/// When `output` is `None` the rendered score is played through the default
/// audio device; when it is `Some` the score is written to that exact path.
/// When `watch` is `true` the score is compiled and played after a file change,
/// then recompiled and replayed after later changes; `watch` and `output` are
/// mutually exclusive.
#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub input: String,
    pub output: Option<PathBuf>,
    pub watch: bool,
}

/// Parse the arguments after the program name.
///
/// `-o OUTPUTFILE` and `-w`/`--watch` are accepted before or after the single
/// positional input path. Missing, repeated, or valueless `-o`, repeated watch
/// options, watch combined with an output path, unknown options, and extra
/// positional arguments are reported as usage errors.
pub fn parse(arguments: &[String]) -> Result<Invocation> {
    let mut input: Option<String> = None;
    let mut output: Option<PathBuf> = None;
    let mut watch = false;
    let mut index = 0;

    while index < arguments.len() {
        let argument = arguments[index].as_str();
        if argument == "-o" {
            if output.is_some() {
                return Err(usage("option '-o' may only be given once"));
            }
            if watch {
                return Err(usage(WATCH_OUTPUT_CONFLICT));
            }
            let value = arguments
                .get(index + 1)
                .ok_or_else(|| usage("option '-o' requires an output path"))?;
            output = Some(PathBuf::from(value));
            index += 2;
        } else if argument == "-w" || argument == "--watch" {
            if watch {
                return Err(usage("option '-w' may only be given once"));
            }
            if output.is_some() {
                return Err(usage(WATCH_OUTPUT_CONFLICT));
            }
            watch = true;
            index += 1;
        } else if argument.len() > 1 && argument.starts_with('-') {
            return Err(usage(format!("unknown option '{}'", argument)));
        } else if input.is_some() {
            return Err(usage(format!("unexpected extra argument '{}'", argument)));
        } else {
            input = Some(arguments[index].clone());
            index += 1;
        }
    }

    let input = input.ok_or_else(|| usage("missing input path"))?;
    Ok(Invocation {
        input,
        output,
        watch,
    })
}

fn usage(message: impl std::fmt::Display) -> Error {
    Error::new(format!("{}\n{}", message, USAGE))
}

/// Resolve the input argument.
///
/// The exact path is tried first. If it does not exist and has no extension,
/// the same path with `.ln` appended is tried.
pub fn resolve_input(argument: &str) -> Result<PathBuf> {
    let exact = PathBuf::from(argument);
    if exact.exists() {
        return Ok(exact);
    }
    if exact.extension().is_none() {
        let mut appended = exact.clone().into_os_string();
        appended.push(".ln");
        let with_extension = PathBuf::from(appended);
        if with_extension.exists() {
            return Ok(with_extension);
        }
    }
    Err(Error::new(format!("input file '{}' not found", argument)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(arguments: &[&str]) -> Invocation {
        let owned: Vec<String> = arguments.iter().map(|s| s.to_string()).collect();
        parse(&owned).unwrap()
    }

    fn parse_err(arguments: &[&str]) -> String {
        let owned: Vec<String> = arguments.iter().map(|s| s.to_string()).collect();
        parse(&owned).unwrap_err().message
    }

    #[test]
    fn input_only_means_playback() {
        assert_eq!(
            parse_ok(&["song.ln"]),
            Invocation {
                input: "song.ln".to_string(),
                output: None,
                watch: false,
            }
        );
    }

    #[test]
    fn output_before_or_after_input() {
        let expected = Invocation {
            input: "song.ln".to_string(),
            output: Some(PathBuf::from("out.wav")),
            watch: false,
        };
        assert_eq!(parse_ok(&["-o", "out.wav", "song.ln"]), expected);
        assert_eq!(parse_ok(&["song.ln", "-o", "out.wav"]), expected);
    }

    #[test]
    fn watch_before_or_after_input() {
        let expected = Invocation {
            input: "song.ln".to_string(),
            output: None,
            watch: true,
        };
        assert_eq!(parse_ok(&["-w", "song.ln"]), expected);
        assert_eq!(parse_ok(&["song.ln", "-w"]), expected);
        assert_eq!(parse_ok(&["--watch", "song.ln"]), expected);
        assert_eq!(parse_ok(&["song.ln", "--watch"]), expected);
    }

    #[test]
    fn watch_has_no_output_path() {
        assert_eq!(parse_ok(&["-w", "song.ln"]).output, None);
    }

    #[test]
    fn repeated_watch_is_rejected() {
        assert!(parse_err(&["-w", "-w", "song.ln"]).contains("once"));
        assert!(parse_err(&["--watch", "song.ln", "--watch"]).contains("once"));
        assert!(parse_err(&["-w", "song.ln", "--watch"]).contains("once"));
    }

    #[test]
    fn watch_and_output_are_mutually_exclusive_in_either_order() {
        assert!(parse_err(&["-w", "-o", "out.wav", "song.ln"]).contains("cannot be combined"));
        assert!(parse_err(&["--watch", "song.ln", "-o", "out.wav"]).contains("cannot be combined"));
        assert!(parse_err(&["-o", "out.wav", "-w", "song.ln"]).contains("cannot be combined"));
        assert!(parse_err(&["song.ln", "--watch", "-o", "out.wav"]).contains("cannot be combined"));
    }

    #[test]
    fn output_path_is_preserved_exactly() {
        // No extension is added or replaced.
        assert_eq!(
            parse_ok(&["-o", "mix", "song.ln"]).output,
            Some(PathBuf::from("mix"))
        );
        assert_eq!(
            parse_ok(&["-o", "nested/dir/mix.dat", "song.ln"]).output,
            Some(PathBuf::from("nested/dir/mix.dat"))
        );
    }

    #[test]
    fn argument_errors() {
        assert!(parse_err(&[]).contains("missing input path"));
        assert!(parse_err(&["-o"]).contains("requires an output path"));
        assert!(parse_err(&["-o", "a.wav", "-o", "b.wav", "song.ln"]).contains("once"));
        assert!(parse_err(&["--help", "song.ln"]).contains("unknown option"));
        assert!(parse_err(&["-x", "song.ln"]).contains("unknown option"));
        assert!(parse_err(&["a.ln", "b.ln"]).contains("extra argument"));
    }

    #[test]
    fn every_argument_error_includes_usage() {
        let owned = vec!["a.ln".to_string(), "b.ln".to_string()];
        let message = parse(&owned).unwrap_err().message;
        assert!(message.contains(USAGE));
    }

    #[test]
    fn resolves_exact_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let exact = dir.path().join("song.ln");
        std::fs::write(&exact, "").unwrap();
        assert_eq!(resolve_input(exact.to_str().unwrap()).unwrap(), exact);

        let extensionless = dir.path().join("track");
        std::fs::write(dir.path().join("track.ln"), "").unwrap();
        assert_eq!(
            resolve_input(extensionless.to_str().unwrap()).unwrap(),
            dir.path().join("track.ln")
        );

        assert!(resolve_input(dir.path().join("missing").to_str().unwrap()).is_err());
    }
}
