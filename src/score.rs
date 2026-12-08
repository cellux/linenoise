//! Line-oriented parsing of a `.ln` score into items.
//!
//! A score is a sequence of statements separated by blank lines. Blank and
//! whitespace-only lines are retained as explicit [`Item::Separator`] values so
//! the evaluator can group commands into sequential patterns; comment-only
//! lines are ignored and never separate patterns.

use crate::error::{Error, Result};
use crate::util::is_slot_name;

const COMMANDS: &[&str] = &["sine"];

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub line: usize,
    pub prefix: String,
    pub name: String,
    pub params: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// One or more whitespace-separated `NAME=VALUE` settings.
    Settings {
        line: usize,
        assignments: Vec<(String, String)>,
    },
    /// `NAME: VALUE` slot definition.
    Slot {
        line: usize,
        name: String,
        value: String,
    },
    /// `:[PREFIX] COMMAND [NAME=VALUE ...]`.
    Command(Command),
}

/// One item in the parsed source stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A blank or whitespace-only line. It commits the currently open pattern;
    /// comment-only lines are not separators.
    Separator,
    /// A settings line, slot definition, or command.
    Statement(Statement),
}

/// Parse a complete source file.
///
/// Comment-only lines are ignored. A blank or whitespace-only line becomes a
/// separator, and a run of blank lines collapses to a single separator so that
/// repeated separators cannot create empty patterns or advance time.
pub fn parse(source: &str) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !matches!(items.last(), Some(Item::Separator)) {
                items.push(Item::Separator);
            }
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(body) = trimmed.strip_prefix(':') {
            items.push(Item::Statement(Statement::Command(parse_command(
                body, line,
            )?)));
            continue;
        }
        if let Some(colon) = trimmed.find(':') {
            let equals = trimmed.find('=');
            if equals.is_none_or(|e| colon < e) {
                let name = &trimmed[..colon];
                if !is_slot_name(name) {
                    return Err(Error::at(line, format!("invalid slot name '{}'", name)));
                }
                let value = trimmed[colon + 1..].trim().to_string();
                items.push(Item::Statement(Statement::Slot {
                    line,
                    name: name.to_string(),
                    value,
                }));
                continue;
            }
        }
        items.push(Item::Statement(parse_settings(trimmed, line)?));
    }
    Ok(items)
}

fn parse_settings(text: &str, line: usize) -> Result<Statement> {
    let mut assignments = Vec::new();
    for token in text.split_whitespace() {
        let equals = token
            .find('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        let name = &token[..equals];
        let value = &token[equals + 1..];
        if name.is_empty() || value.is_empty() {
            return Err(Error::at(line, format!("invalid assignment '{}'", token)));
        }
        assignments.push((name.to_string(), value.to_string()));
    }
    if assignments.is_empty() {
        return Err(Error::at(line, "empty settings line"));
    }
    Ok(Statement::Settings { line, assignments })
}

fn parse_command(body: &str, line: usize) -> Result<Command> {
    let mut parts = body.split_whitespace();
    let first = parts
        .next()
        .ok_or_else(|| Error::at(line, "empty command after ':'"))?;

    // A command is either the first token on its own, or a separate prefix
    // token followed by the command name.
    let (prefix, name) = if COMMANDS.contains(&first) {
        (String::new(), first.to_string())
    } else {
        if !is_prefix(first) {
            return Err(Error::at(line, format!("unknown command '{}'", first)));
        }
        let name = parts.next().ok_or_else(|| {
            Error::at(line, format!("expected a command after prefix '{}'", first))
        })?;
        if !COMMANDS.contains(&name) {
            return Err(Error::at(line, format!("unknown command '{}'", name)));
        }
        (first.to_string(), name.to_string())
    };

    let mut params = Vec::new();
    for part in parts {
        let equals = part
            .find('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", part)))?;
        let pname = &part[..equals];
        let pvalue = &part[equals + 1..];
        if pname.is_empty() || pvalue.is_empty() {
            return Err(Error::at(line, format!("invalid parameter '{}'", part)));
        }
        params.push((pname.to_string(), pvalue.to_string()));
    }

    Ok(Command {
        line,
        prefix,
        name,
        params,
    })
}

/// A command prefix is one to three base-36 characters, always separated from
/// the command name by whitespace.
fn is_prefix(token: &str) -> bool {
    !token.is_empty() && token.len() <= 3 && token.chars().all(crate::util::is_base36)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_statements() {
        let source = "# comment\n\nbpm=120 step=1b\n0: 01234567\n: sine pitch=C4+$0\n";
        let items = parse(source).unwrap();
        assert_eq!(items.len(), 4);
        // The blank line on line 2 is retained as a separator.
        assert_eq!(items[0], Item::Separator);
        assert_eq!(
            items[1],
            Item::Statement(Statement::Settings {
                line: 3,
                assignments: vec![
                    ("bpm".to_string(), "120".to_string()),
                    ("step".to_string(), "1b".to_string()),
                ],
            })
        );
        assert_eq!(
            items[2],
            Item::Statement(Statement::Slot {
                line: 4,
                name: "0".to_string(),
                value: "01234567".to_string(),
            })
        );
        match &items[3] {
            Item::Statement(Statement::Command(c)) => {
                assert_eq!(c.line, 5);
                assert_eq!(c.prefix, "");
                assert_eq!(c.name, "sine");
                assert_eq!(c.params, vec![("pitch".to_string(), "C4+$0".to_string())]);
            }
            _ => panic!("expected command"),
        }
    }

    #[test]
    fn blank_and_whitespace_lines_are_separators() {
        let items = parse("bpm=120\n   \n: sine\n\t\n: sine\n").unwrap();
        assert_eq!(
            items,
            vec![
                Item::Statement(Statement::Settings {
                    line: 1,
                    assignments: vec![("bpm".to_string(), "120".to_string())],
                }),
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 3,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                })),
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 5,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                })),
            ]
        );
    }

    #[test]
    fn comment_only_lines_are_not_separators() {
        let items = parse(": sine\n# just a comment\n   # indented comment\n: sine\n").unwrap();
        assert!(!items.contains(&Item::Separator));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn consecutive_blank_lines_collapse_to_one_separator() {
        let items = parse("\n\n: sine\n\n\n\n: sine\n\n\n").unwrap();
        assert_eq!(
            items,
            vec![
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 3,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                })),
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 7,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                })),
                Item::Separator,
            ]
        );
    }

    #[test]
    fn comment_between_blank_lines_does_not_split_the_separator() {
        // The comment is ignored, so the two blank lines still collapse.
        let items = parse(": sine\n\n# comment\n\n: sine\n").unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[1], Item::Separator);
    }

    #[test]
    fn prefix_splitting() {
        // No prefix.
        let bare = parse_command("sine", 1).unwrap();
        assert_eq!(bare.prefix, "");
        assert_eq!(bare.name, "sine");

        // Prefix and command are whitespace-separated tokens.
        let command = parse_command("123 sine pitch=C4", 1).unwrap();
        assert_eq!(command.prefix, "123");
        assert_eq!(command.name, "sine");
        assert_eq!(
            command.params,
            vec![("pitch".to_string(), "C4".to_string())]
        );

        // The prefix may not be glued to the command name.
        assert!(parse_command("123sine", 1).is_err());
        assert!(parse_command("1234 sine", 1).is_err());
        assert!(parse_command("123", 1).is_err());
        assert!(parse_command("sinex", 1).is_err());

        // Uppercase is reserved.
        assert!(parse_command("ABC sine", 1).is_err());
        assert!(parse_command("SINE", 1).is_err());
    }

    #[test]
    fn rejects_bad_assignments() {
        assert!(parse("bpm = 120\n").is_err());
        assert!(parse("bpm\n").is_err());
        assert!(parse("abcde: 1\n").is_err());
        assert!(parse("Abc: 1\n").is_err());
    }
}
