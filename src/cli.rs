//! Input path resolution and output path derivation.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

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

/// Derive the `.wav` output path from a resolved input path.
pub fn output_path(input: &Path) -> PathBuf {
    match input.extension() {
        Some(_) => input.with_extension("wav"),
        None => {
            let mut appended = input.as_os_str().to_owned();
            appended.push(".wav");
            PathBuf::from(appended)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_names() {
        assert_eq!(output_path(Path::new("song.ln")), PathBuf::from("song.wav"));
        assert_eq!(
            output_path(Path::new("dir/song.ln")),
            PathBuf::from("dir/song.wav")
        );
        assert_eq!(output_path(Path::new("song")), PathBuf::from("song.wav"));
        assert_eq!(
            output_path(Path::new("dir/song")),
            PathBuf::from("dir/song.wav")
        );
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
