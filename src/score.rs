//! Line-oriented parsing of a `.ln` score into items.
//!
//! A score is a sequence of statements separated by blank lines. Blank and
//! whitespace-only lines are retained as explicit [`Item::Separator`] values so
//! the evaluator can group commands into sequential patterns; comment-only
//! lines are ignored and never separate patterns.
//!
//! A line whose only content is `/` or `.` is a selection marker. Selection
//! markers commit the open pattern like a blank line but are structural: they
//! are never parsed as commands, settings, or comments. The parser stops at the
//! first end marker (`.`), so source after it is neither parsed nor validated.
//!
//! A physical line ending in an unescaped backslash continues onto the next
//! physical line. Continuation is folded before statement parsing, so a long
//! command or assignment may span several lines; diagnostics use the first
//! physical line of the logical line.

use crate::error::{Error, Result};
use crate::util::is_identifier;

const SIGNAL_CONSTRUCTORS: &[&str] = &["env", "adsr", "slide", "lfo"];

/// Built-in command and DSP/stack word names that cannot name a block.
pub const RESERVED_WORDS: &[&str] = &[
    "sine",
    "bus",
    "dup",
    "drop",
    "swap",
    "over",
    "rot",
    "add",
    "sub",
    "mul",
    "mix",
    "gain",
    "osc",
    "filter",
    "distort",
    "crush",
    "phaser",
    "ringmod",
    "compress",
    "eq",
    "pan",
    "delay",
    "chorus",
    "lfo",
    "slew",
    "sh",
    "follow",
    "send",
    "fold",
    "comb",
    "allpass",
    "formant",
    "dcblock",
    "reverb",
    "diffuse",
    "limit",
    "gate",
    "transient",
    "clip",
    "width",
    "haas",
    "lr.split",
    "lr.merge",
    "ms.split",
    "ms.merge",
];

/// Score/timing builtins that may not be bound on block-local assignment lines
/// or passed as sub-block call arguments.
const TIMING_BUILTINS: &[&str] = &[
    "sr", "ch", "bits", "bpm", "step", "scale", "root", "mode", "dur", "tie", "degree",
];

/// A user-defined stack block: a named, reusable sequence of assignment and
/// word-invocation lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub line: usize,
    pub name: String,
    pub body: Vec<BlockLine>,
}

/// How a trailing tap suffix captures the top of the stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapMode {
    /// `>name`: leaves the frame on the stack.
    Peek,
    /// `>>name`: pops the frame.
    Pop,
}

/// A trailing `>name` / `>>name` tap suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapSuffix {
    pub mode: TapMode,
    pub name: String,
}

/// One line of a block body.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockLine {
    /// One or more `NAME=VALUE` local helper variables, visible to later lines.
    Assign {
        line: usize,
        assignments: Vec<(String, String)>,
    },
    /// `WORD [NAME=VALUE ...] [>T | >>T]`, invoking a built-in DSP word or
    /// sub-block.
    Word {
        line: usize,
        word: String,
        params: Vec<(String, String)>,
        tap: Option<TapSuffix>,
    },
    /// `($... | ~...) [>T | >>T]`: push a tapped signal or control expression.
    SignalPush {
        line: usize,
        expr: String,
        tap: Option<TapSuffix>,
    },
    /// `<NAME [>T | >>T]`: push the previous sample of a tap in this section.
    FeedbackPush {
        line: usize,
        name: String,
        tap: Option<TapSuffix>,
    },
    /// `@NAME [>T | >>T]`: push a score-level bus's stereo audio.
    BusRead {
        line: usize,
        name: String,
        tap: Option<TapSuffix>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub line: usize,
    pub prefix: String,
    pub name: String,
    pub params: Vec<(String, String)>,
    /// `>>@NAME`: exclusive primary destination (defaults to `@master`).
    pub route: Option<String>,
    /// `>@NAME` / `>@NAME*EXPR` parallel sends, in source order.
    pub sends: Vec<(String, Option<String>)>,
}

/// A top-level `@NAME:` score-level mix bus strip.
#[derive(Debug, Clone, PartialEq)]
pub struct BusBlock {
    pub line: usize,
    pub name: String,
    /// Raw `tail=VALUE` header token, parsed as a duration by the evaluator.
    pub tail: Option<String>,
    /// `>>@TARGET` exclusive output target.
    pub route: Option<String>,
    pub body: Vec<BlockLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// One or more whitespace-separated `NAME=VALUE` settings.
    Settings {
        line: usize,
        assignments: Vec<(String, String)>,
    },
    /// `&NAME: VALUE` ordinary sequence slot definition.
    Slot {
        line: usize,
        name: String,
        value: String,
    },
    /// `~NAME: CONSTRUCTOR ...` time-varying signal declaration.
    Signal {
        line: usize,
        name: String,
        value: String,
    },
    /// `:[PREFIX] COMMAND [NAME=VALUE ...]`.
    Command(Command),
    /// A bare `NAME:` stack-block definition.
    Block(Block),
    /// A top-level `@NAME:` score-level mix bus definition.
    Bus(BusBlock),
}

/// One item in the parsed source stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A blank or whitespace-only line. It commits the currently open pattern;
    /// comment-only lines are not separators.
    Separator,
    /// A standalone `/` line. It commits the open pattern, moves the selection
    /// start to this source position, and discards previously selected audio.
    SelectionStart,
    /// A standalone `.` line. It commits the open pattern, ends the selected
    /// interval, and stops parsing; source after it is ignored.
    SelectionEnd,
    /// A settings line, slot definition, or command.
    Statement(Statement),
}

/// Fold physical lines into logical lines, joining trailing-backslash
/// continuations with one space and preserving the first physical line number.
///
/// A comment-only physical line never continues, so it cannot swallow the line
/// after it. A trailing backslash at end-of-file is an error.
fn fold_lines(source: &str) -> Result<Vec<(String, usize)>> {
    let mut out = Vec::new();
    let mut lines = source.lines().enumerate();
    while let Some((index, raw)) = lines.next() {
        let line = index + 1;
        let mut text = raw.to_string();
        let comment = raw.trim_start().starts_with('#');
        if !comment {
            while let Some(stripped) = strip_continuation(&text) {
                text = stripped.to_string();
                match lines.next() {
                    Some((_, next)) => {
                        text.push(' ');
                        text.push_str(next);
                    }
                    None => {
                        return Err(Error::at(line, "line continuation at end of file"));
                    }
                }
            }
        }
        out.push((text, line));
    }
    Ok(out)
}

/// Remove a trailing continuation backslash, respecting escaped pairs.
///
/// Returns the line without the final backslash when an odd number of trailing
/// backslashes makes the last one an unescaped continuation marker.
fn strip_continuation(line: &str) -> Option<&str> {
    let trimmed = line.trim_end_matches([' ', '\t']);
    let backslashes = trimmed.len() - trimmed.trim_end_matches('\\').len();
    if backslashes % 2 == 1 {
        Some(&trimmed[..trimmed.len() - 1])
    } else {
        None
    }
}

/// Parse a source file up to and including the first end marker.
///
/// Comment-only lines are ignored. A blank or whitespace-only line becomes a
/// separator, and a run of blank lines collapses to a single separator so that
/// repeated separators cannot create empty patterns or advance time. A line that
/// trims to exactly `/` or `.` becomes a selection marker; parsing stops at the
/// first end marker, so trailing source is never validated.
pub fn parse(source: &str) -> Result<Vec<Item>> {
    if source.contains('\u{1}') {
        return Err(Error::new(
            "source may not contain the internal sentinel byte U+0001",
        ));
    }
    let lines = fold_lines(source)?;
    let mut items = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let (raw, line) = &lines[index];
        let line = *line;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !matches!(items.last(), Some(Item::Separator)) {
                items.push(Item::Separator);
            }
            index += 1;
            continue;
        }
        if trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        if trimmed == "/" {
            items.push(Item::SelectionStart);
            index += 1;
            continue;
        }
        if trimmed == "." {
            items.push(Item::SelectionEnd);
            break;
        }
        if trimmed.starts_with('@') {
            let (bus, next) = parse_bus(&lines, index, trimmed, line)?;
            items.push(Item::Statement(Statement::Bus(bus)));
            index = next;
            continue;
        }
        if let Some(body) = trimmed.strip_prefix(':') {
            items.push(Item::Statement(Statement::Command(parse_command(
                body, line,
            )?)));
            index += 1;
            continue;
        }
        if let Some(colon) = trimmed.find(':') {
            let equals = trimmed.find('=');
            if equals.is_none_or(|e| colon < e) {
                let head = &trimmed[..colon];
                let value = trimmed[colon + 1..].trim().to_string();
                if let Some(name) = head.strip_prefix('&') {
                    if !is_identifier(name) {
                        return Err(Error::at(line, format!("invalid slot name '{}'", name)));
                    }
                    items.push(Item::Statement(Statement::Slot {
                        line,
                        name: name.to_string(),
                        value,
                    }));
                    index += 1;
                    continue;
                }
                if let Some(name) = head.strip_prefix('~') {
                    if !is_identifier(name) {
                        return Err(Error::at(line, format!("invalid signal name '{}'", name)));
                    }
                    match value.split_whitespace().next() {
                        Some(token) if SIGNAL_CONSTRUCTORS.contains(&token) => {
                            items.push(Item::Statement(Statement::Signal {
                                line,
                                name: name.to_string(),
                                value,
                            }));
                        }
                        Some(_) => {
                            return Err(Error::at(
                                line,
                                format!("unknown signal constructor in '{}'", value),
                            ))
                        }
                        None => {
                            return Err(Error::at(line, "empty signal declaration"));
                        }
                    }
                    index += 1;
                    continue;
                }
                if value.is_empty() {
                    // A bare `NAME:` with an empty remainder defines a block.
                    let (block, next) = parse_block(&lines, index, head, line)?;
                    items.push(Item::Statement(Statement::Block(block)));
                    index = next;
                    continue;
                }
                // A non-empty bare colon definition keeps the old diagnostic.
                return Err(Error::at(
                    line,
                    format!(
                        "bare colon definition '{}:' is not allowed; use '&{}:' for a sequence slot, '~{}:' for a signal, or '{}:' with an empty body for a block",
                        head, head, head, head
                    ),
                ));
            }
        }
        items.push(Item::Statement(parse_settings(trimmed, line)?));
        index += 1;
    }
    Ok(items)
}

/// The head of a colon definition whose colon precedes any `=`, if any.
fn is_bare_colon(trimmed: &str) -> Option<&str> {
    match trimmed.find(':') {
        Some(colon) if trimmed.find('=').is_none_or(|equals| colon < equals) => {
            Some(&trimmed[..colon])
        }
        _ => None,
    }
}

/// Parse a `NAME:` block header at `header_index` and its body lines.
///
/// Leading blank and comment lines are skipped. The body runs across
/// consecutive non-blank lines (`#` comments do not end it) until a blank line,
/// a selection marker, or EOF. Returns the block and the index of the first
/// line after it.
fn parse_block(
    lines: &[(String, usize)],
    header_index: usize,
    name: &str,
    header_line: usize,
) -> Result<(Block, usize)> {
    if !is_identifier(name) {
        return Err(Error::at(
            header_line,
            format!("invalid block name '{}'", name),
        ));
    }
    if RESERVED_WORDS.contains(&name) {
        return Err(Error::at(
            header_line,
            format!("'{}' is a reserved word and cannot name a block", name),
        ));
    }
    let empty = || Error::at(header_line, "empty block definition");
    let mut index = header_index + 1;
    while index < lines.len() {
        let trimmed = lines[index].0.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        break;
    }
    if index >= lines.len() {
        return Err(empty());
    }
    let first = lines[index].0.trim();
    if first == "/"
        || first == "."
        || first.starts_with(':')
        || first.starts_with('&')
        || is_bare_colon(first).is_some()
    {
        return Err(empty());
    }
    let mut body = Vec::new();
    while index < lines.len() {
        let (raw, line) = &lines[index];
        let line = *line;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            break;
        }
        if trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        if trimmed == "/" || trimmed == "." {
            break;
        }
        body.push(parse_block_line(trimmed, line)?);
        index += 1;
    }
    Ok((
        Block {
            line: header_line,
            name: name.to_string(),
            body,
        },
        index,
    ))
}

/// Parse a top-level `@NAME:` bus header and its body lines.
fn parse_bus(
    lines: &[(String, usize)],
    header_index: usize,
    trimmed: &str,
    header_line: usize,
) -> Result<(BusBlock, usize)> {
    let rest = &trimmed[1..];
    let colon = rest
        .find(':')
        .ok_or_else(|| Error::at(header_line, "a bus definition must be written '@NAME:'"))?;
    let name = &rest[..colon];
    if !is_identifier(name) {
        return Err(Error::at(
            header_line,
            format!("invalid bus name '@{}'", name),
        ));
    }
    let mut tail = None;
    let mut route = None;
    for token in rest[colon + 1..].split_whitespace() {
        if let Some(value) = token.strip_prefix("tail=") {
            if value.is_empty() {
                return Err(Error::at(header_line, "empty 'tail' value"));
            }
            if tail.is_some() {
                return Err(Error::at(header_line, "duplicate 'tail' parameter"));
            }
            tail = Some(value.to_string());
        } else if let Some(target) = token.strip_prefix(">>@") {
            if !is_identifier(target) {
                return Err(Error::at(
                    header_line,
                    format!("invalid bus route '{}'", token),
                ));
            }
            if route.is_some() {
                return Err(Error::at(
                    header_line,
                    "a bus may have at most one '>>@bus' route",
                ));
            }
            route = Some(target.to_string());
        } else {
            return Err(Error::at(
                header_line,
                format!("unexpected bus header token '{}'", token),
            ));
        }
    }
    if name == "master" && route.is_some() {
        return Err(Error::at(
            header_line,
            "'@master' cannot route to another bus",
        ));
    }
    let empty = || Error::at(header_line, "empty bus definition");
    let mut index = header_index + 1;
    while index < lines.len() {
        let trimmed = lines[index].0.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        break;
    }
    if index >= lines.len() {
        return Err(empty());
    }
    let first = lines[index].0.trim();
    if first == "/"
        || first == "."
        || first.starts_with(':')
        || first.starts_with('&')
        || is_bare_colon(first).is_some()
    {
        return Err(empty());
    }
    let mut body = Vec::new();
    while index < lines.len() {
        let (raw, line) = &lines[index];
        let line = *line;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            break;
        }
        if trimmed.starts_with('#') {
            index += 1;
            continue;
        }
        if trimmed == "/" || trimmed == "." {
            break;
        }
        body.push(parse_block_line(trimmed, line)?);
        index += 1;
    }
    Ok((
        BusBlock {
            line: header_line,
            name: name.to_string(),
            tail,
            route,
            body,
        },
        index,
    ))
}

/// Parse one non-blank, non-comment block body line.
fn parse_block_line(trimmed: &str, line: usize) -> Result<BlockLine> {
    if trimmed.starts_with(':') || trimmed.starts_with('&') {
        return Err(Error::at(
            line,
            "commands and slots are not allowed inside a block",
        ));
    }
    if is_bare_colon(trimmed).is_some() {
        return Err(Error::at(
            line,
            "colon definitions are not allowed inside a block",
        ));
    }
    let mut tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let first = tokens[0];
    // `$...` / `~...` signal pushes, `<name` feedback pushes, and `@name` bus
    // reads are classified before `NAME=VALUE` so braced defaults such as
    // `${x=0.5}` are not mistaken for assignments.
    if first.starts_with('$') || first.starts_with('~') {
        let tap = strip_tap(&mut tokens, line)?;
        if tokens.len() != 1 {
            return Err(Error::at(
                line,
                "a signal push line takes one expression and an optional tap suffix",
            ));
        }
        return Ok(BlockLine::SignalPush {
            line,
            expr: tokens[0].to_string(),
            tap,
        });
    }
    if let Some(rest) = first.strip_prefix('<') {
        let tap = strip_tap(&mut tokens, line)?;
        if tokens.len() != 1 {
            return Err(Error::at(
                line,
                "a feedback push line takes one name and an optional tap suffix",
            ));
        }
        if !is_identifier(rest) {
            return Err(Error::at(
                line,
                format!("invalid feedback name '<{}'", rest),
            ));
        }
        return Ok(BlockLine::FeedbackPush {
            line,
            name: rest.to_string(),
            tap,
        });
    }
    if let Some(rest) = first.strip_prefix('@') {
        let tap = strip_tap(&mut tokens, line)?;
        if tokens.len() != 1 {
            return Err(Error::at(
                line,
                "a bus read line takes one name and an optional tap suffix",
            ));
        }
        if !is_identifier(rest) {
            return Err(Error::at(line, format!("invalid bus name '@{}'", rest)));
        }
        return Ok(BlockLine::BusRead {
            line,
            name: rest.to_string(),
            tap,
        });
    }
    if first.starts_with('>') {
        return Err(Error::at(
            line,
            "a tap suffix must follow a word, expression, or name",
        ));
    }
    if first.contains('=') {
        let Statement::Settings { assignments, .. } = parse_settings(trimmed, line)? else {
            unreachable!("parse_settings always yields settings")
        };
        for (name, _) in &assignments {
            check_block_binding(name, line)?;
        }
        return Ok(BlockLine::Assign { line, assignments });
    }
    let tap = strip_tap(&mut tokens, line)?;
    let first = tokens[0];
    if !is_identifier(first) {
        return Err(Error::at(line, format!("invalid block word '{}'", first)));
    }
    let mut params = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for token in tokens.iter().skip(1) {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        if !is_identifier(name) || value.is_empty() {
            return Err(Error::at(line, format!("invalid parameter '{}'", token)));
        }
        if seen.contains(&name) {
            return Err(Error::at(line, format!("duplicate parameter '{}'", name)));
        }
        seen.push(name);
        if !RESERVED_WORDS.contains(&first) {
            check_block_binding(name, line)?;
        }
        params.push((name.to_string(), value.to_string()));
    }
    Ok(BlockLine::Word {
        line,
        word: first.to_string(),
        params,
        tap,
    })
}

/// Pop a trailing `>NAME` / `>>NAME` tap suffix from `tokens`.
///
/// A suffix must be the final token, at most one is allowed, and a standalone
/// suffix with no preceding word is a parse error.
fn strip_tap(tokens: &mut Vec<&str>, line: usize) -> Result<Option<TapSuffix>> {
    let Some(last) = tokens.last() else {
        return Ok(None);
    };
    if !last.starts_with('>') {
        return Ok(None);
    }
    let suffix = parse_tap_suffix(last, line)?;
    tokens.pop();
    if tokens.is_empty() {
        return Err(Error::at(
            line,
            "a tap suffix must follow a word, expression, or name",
        ));
    }
    if tokens.iter().any(|token| token.starts_with('>')) {
        return Err(Error::at(
            line,
            "at most one tap suffix is allowed per line",
        ));
    }
    Ok(Some(suffix))
}

/// Parse one `>NAME` / `>>NAME` tap suffix token.
fn parse_tap_suffix(token: &str, line: usize) -> Result<TapSuffix> {
    let (mode, name) = if let Some(rest) = token.strip_prefix(">>") {
        (TapMode::Pop, rest)
    } else if let Some(rest) = token.strip_prefix('>') {
        (TapMode::Peek, rest)
    } else {
        return Err(Error::at(line, format!("invalid tap suffix '{}'", token)));
    };
    if !is_identifier(name) {
        return Err(Error::at(line, format!("invalid tap name '{}'", name)));
    }
    check_block_binding(name, line)?;
    Ok(TapSuffix {
        mode,
        name: name.to_string(),
    })
}

/// Reject score/timing builtins as block-local bindings or call arguments.
fn check_block_binding(name: &str, line: usize) -> Result<()> {
    if TIMING_BUILTINS.contains(&name) {
        return Err(Error::at(
            line,
            format!("'{}' cannot be bound inside a block", name),
        ));
    }
    Ok(())
}

fn parse_settings(text: &str, line: usize) -> Result<Statement> {
    let mut assignments = Vec::new();
    for token in text.split_whitespace() {
        let equals = token
            .find('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        let name = &token[..equals];
        let value = &token[equals + 1..];
        if !is_identifier(name) || value.is_empty() {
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
    // An unprefixed command is written with whitespace immediately after the
    // colon; a prefix is adjacent to the colon and separated from the command
    // name by whitespace. Thus `: sine` has no prefix while `:A_ sine` uses
    // `A_`.
    let (prefix, rest) = if body.starts_with([' ', '\t']) {
        (String::new(), body.trim_start())
    } else {
        let end = body
            .find([' ', '\t'])
            .ok_or_else(|| Error::at(line, "expected whitespace after a command prefix"))?;
        let prefix = &body[..end];
        if !is_identifier(prefix) {
            return Err(Error::at(
                line,
                format!("invalid command prefix '{}'", prefix),
            ));
        }
        (prefix.to_string(), body[end..].trim_start())
    };

    let mut parts = rest.split_whitespace();
    let name = parts
        .next()
        .ok_or_else(|| Error::at(line, "empty command after ':'"))?;
    if !is_identifier(name) {
        return Err(Error::at(line, format!("invalid command name '{}'", name)));
    }

    let mut params = Vec::new();
    let mut route: Option<String> = None;
    let mut sends: Vec<(String, Option<String>)> = Vec::new();
    for part in parts {
        // Routing suffixes are recognized before `NAME=VALUE` so
        // `>@dub*${lvl=0.5}` is a send, not a malformed parameter.
        if let Some(rest) = part.strip_prefix(">>") {
            let target = rest.strip_prefix('@').filter(|name| is_identifier(name));
            let Some(target) = target else {
                return Err(Error::at(line, format!("invalid route '{}'", part)));
            };
            if route.is_some() {
                return Err(Error::at(
                    line,
                    "command may have at most one '>>@bus' route",
                ));
            }
            route = Some(target.to_string());
            continue;
        }
        if let Some(rest) = part.strip_prefix('>') {
            let rest = rest
                .strip_prefix('@')
                .ok_or_else(|| Error::at(line, format!("invalid send '{}'", part)))?;
            let (target, gain) = match rest.split_once('*') {
                Some((target, expr)) => {
                    if expr.is_empty() {
                        return Err(Error::at(line, format!("empty send gain in '{}'", part)));
                    }
                    (target, Some(expr.to_string()))
                }
                None => (rest, None),
            };
            if !is_identifier(target) {
                return Err(Error::at(line, format!("invalid send '{}'", part)));
            }
            sends.push((target.to_string(), gain));
            continue;
        }
        let equals = part
            .find('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", part)))?;
        let pname = &part[..equals];
        let pvalue = &part[equals + 1..];
        if !is_identifier(pname) || pvalue.is_empty() {
            return Err(Error::at(line, format!("invalid parameter '{}'", part)));
        }
        params.push((pname.to_string(), pvalue.to_string()));
    }

    Ok(Command {
        line,
        prefix,
        name: name.to_string(),
        params,
        route,
        sends,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_standalone_selection_markers() {
        let items = parse("  /  \n: sine\n\t.\t\n: sine\n").unwrap();
        assert_eq!(
            items,
            vec![
                Item::SelectionStart,
                Item::Statement(Statement::Command(Command {
                    line: 2,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                    route: None,
                    sends: Vec::new(),
                })),
                Item::SelectionEnd,
            ]
        );
    }

    #[test]
    fn stops_at_the_first_end_marker() {
        // The trailing garbage would be a syntax error if it were parsed.
        let items = parse(": sine\n.\nnot valid (\n/\n").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1], Item::SelectionEnd);
    }

    #[test]
    fn end_marker_without_start_selects_the_prefix() {
        let items = parse(": sine\n.\n").unwrap();
        assert!(matches!(items.last(), Some(Item::SelectionEnd)));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn comments_are_not_markers() {
        let items = parse("# /\n# .\n: sine\n").unwrap();
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], Item::Statement(_)));
    }

    #[test]
    fn markers_with_extra_tokens_are_not_markers() {
        // A marker glued to or mixed with other tokens stays in the ordinary
        // grammar and is rejected as a malformed statement.
        assert!(parse(". 1\n").is_err());
        assert!(parse("/ bpm=120\n").is_err());
        assert!(parse("..\n").is_err());
    }

    #[test]
    fn parses_statements() {
        let source = "# comment\n\nbpm=120 step=1b\n&0: 01234567\n: sine pitch=C4+$0\n";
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
                    route: None,
                    sends: Vec::new(),
                })),
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 5,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                    route: None,
                    sends: Vec::new(),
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
                    route: None,
                    sends: Vec::new(),
                })),
                Item::Separator,
                Item::Statement(Statement::Command(Command {
                    line: 7,
                    prefix: String::new(),
                    name: "sine".to_string(),
                    params: Vec::new(),
                    route: None,
                    sends: Vec::new(),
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
        // No prefix: whitespace immediately after the colon. The body passed
        // here is everything after the colon, so a leading space means no
        // prefix.
        let bare = parse_command(" sine", 1).unwrap();
        assert_eq!(bare.prefix, "");
        assert_eq!(bare.name, "sine");

        // Prefix and command are whitespace-separated tokens; prefixes are
        // unrestricted identifiers.
        let command = parse_command("123 sine pitch=C4", 1).unwrap();
        assert_eq!(command.prefix, "123");
        assert_eq!(command.name, "sine");
        assert_eq!(
            command.params,
            vec![("pitch".to_string(), "C4".to_string())]
        );

        let long = parse_command("A_much_longer_prefix sine", 1).unwrap();
        assert_eq!(long.prefix, "A_much_longer_prefix");
        assert_eq!(long.name, "sine");

        // A prefix must be followed by whitespace and a known command; a
        // colon glued to the command name is not an unprefixed command.
        assert!(parse_command("123sine", 1).is_err());
        assert!(parse_command("123", 1).is_err());
        assert!(parse_command("sine", 1).is_err());
        // Any identifier is accepted as a command name; an unknown name is
        // reported by the evaluator, not the parser.
        assert_eq!(parse_command(" sinex", 1).unwrap().name, "sinex");

        // Arbitrary helper parameters are accepted; malformed ones are not.
        let helpers = parse_command(" sine helper=1", 1).unwrap();
        assert_eq!(
            helpers.params,
            vec![("helper".to_string(), "1".to_string())]
        );
        assert!(parse_command(" sine -bad=1", 1).is_err());
        assert!(parse_command(" sine =1", 1).is_err());
    }

    #[test]
    fn rejects_bad_assignments() {
        assert!(parse("bpm = 120\n").is_err());
        assert!(parse("bpm\n").is_err());
        assert!(parse("a-b: 1\n").is_err());
        assert!(parse("$x: 1\n").is_err());
    }

    #[test]
    fn arbitrary_identifiers_are_accepted() {
        // Names may exceed four characters, start with a digit, and use
        // uppercase letters and underscores. Case is significant.
        let items = parse("Abc_9=1\n&long_slot_name: 012\n&0abc: 1\n&A: 2\n&a: 3\n").unwrap();
        assert_eq!(items.len(), 5);
        match &items[3] {
            Item::Statement(Statement::Slot { name, .. }) => assert_eq!(name, "A"),
            other => panic!("expected slot, got {other:?}"),
        }
        match &items[4] {
            Item::Statement(Statement::Slot { name, .. }) => assert_eq!(name, "a"),
            other => panic!("expected slot, got {other:?}"),
        }
    }

    #[test]
    fn multiple_assignments_and_whitespace_free_values() {
        let items = parse("a=1 b=2 c=3\n").unwrap();
        match &items[0] {
            Item::Statement(Statement::Settings { assignments, .. }) => {
                assert_eq!(assignments.len(), 3);
                assert_eq!(assignments[0], ("a".to_string(), "1".to_string()));
                assert_eq!(assignments[2], ("c".to_string(), "3".to_string()));
            }
            other => panic!("expected settings, got {other:?}"),
        }
        // Values are whitespace-free; a spaced assignment is malformed.
        assert!(parse("a = 1\n").is_err());
        assert!(parse("a=1 2\n").is_err());
    }

    #[test]
    fn trailing_backslash_joins_logical_lines() {
        let items = parse(": sine pitch=C4 \\\n       amp=0.5\n").unwrap();
        assert_eq!(items.len(), 1);
        match &items[0] {
            Item::Statement(Statement::Command(command)) => {
                assert_eq!(command.line, 1);
                assert_eq!(
                    command.params,
                    vec![
                        ("pitch".to_string(), "C4".to_string()),
                        ("amp".to_string(), "0.5".to_string()),
                    ]
                );
            }
            other => panic!("expected command, got {other:?}"),
        }
    }

    #[test]
    fn continuation_preserves_the_first_physical_line() {
        let items = parse("# comment\nbpm=120 \\\n    step=1b\n").unwrap();
        match &items[0] {
            Item::Statement(Statement::Settings { line, .. }) => assert_eq!(*line, 2),
            other => panic!("expected settings, got {other:?}"),
        }
    }

    #[test]
    fn dangling_continuation_is_an_error() {
        let err = parse(": sine \\\n").unwrap_err();
        assert_eq!(err.line, Some(1));
        assert!(err.message.contains("continuation"));
    }

    #[test]
    fn comment_only_lines_never_continue() {
        // The comment's trailing backslash stays inside the comment, so the
        // following command is a separate statement.
        let items = parse("# comment \\\n: sine\n").unwrap();
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], Item::Statement(Statement::Command(_))));
    }

    #[test]
    fn escaped_backslash_does_not_continue() {
        // An even number of trailing backslashes is not a continuation, so the
        // next line stays a separate statement.
        let items = parse("&a: 1\\\\\n: sine\n").unwrap();
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn signal_declarations_are_classified() {
        let items = parse(
            "&levels: 0123\n~env: adsr attack=0.01s:lin decay=0.1s:exp sustain=0.7 release=0.2s:exp\n~s: slide dur=0.1s:lin\n",
        )
        .unwrap();
        assert_eq!(items.len(), 3);
        assert!(matches!(
            &items[0],
            Item::Statement(Statement::Slot { name, .. }) if name == "levels"
        ));
        assert!(matches!(
            &items[1],
            Item::Statement(Statement::Signal { name, .. }) if name == "env"
        ));
        assert!(matches!(
            &items[2],
            Item::Statement(Statement::Signal { name, .. }) if name == "s"
        ));
    }

    #[test]
    fn env_and_adsr_signal_declarations_parse() {
        let items = parse("~e: env decay=0.1s\n~a: adsr release=0.1s\n").unwrap();
        assert_eq!(items.len(), 2);
        assert!(matches!(
            &items[0],
            Item::Statement(Statement::Signal { name, .. }) if name == "e"
        ));
        assert!(matches!(
            &items[1],
            Item::Statement(Statement::Signal { name, .. }) if name == "a"
        ));
        // An empty body and an unknown constructor remain parse errors.
        let err = parse("~e:\n").unwrap_err();
        assert!(
            err.message.contains("empty signal declaration"),
            "{}",
            err.message
        );
        let err = parse("~e: unknown a=1\n").unwrap_err();
        assert!(
            err.message.contains("unknown signal constructor"),
            "{}",
            err.message
        );
    }

    #[test]
    fn spaced_unknown_constructors_are_rejected() {
        let err = parse("~x: wibble a=1\n").unwrap_err();
        assert_eq!(err.line, Some(1));
        assert!(err.message.contains("unknown signal constructor"));
        let err = parse("~x: wibble\n").unwrap_err();
        assert_eq!(err.line, Some(1));
        assert!(err.message.contains("unknown signal constructor"));
    }

    #[test]
    fn bare_colon_definitions_are_rejected() {
        for source in ["0: 0123\n", "env: adsr attack=0s:lin\n", "foo: 1\n"] {
            let err = parse(source).unwrap_err();
            assert_eq!(err.line, Some(1), "source {source:?}");
            assert!(
                err.message.contains("bare colon definition"),
                "source {source:?}: {}",
                err.message
            );
        }
        // A bare `NAME:` header with no body is an empty block definition.
        let err = parse("pad:\n").unwrap_err();
        assert_eq!(err.line, Some(1));
        assert!(err.message.contains("empty block definition"));
    }

    #[test]
    fn block_headers_and_bodies_parse() {
        let items = parse("foo:\n\n# comment\nosc wave=saw\ndup\ngain level=$amp\n").unwrap();
        assert_eq!(items.len(), 1);
        let Item::Statement(Statement::Block(block)) = &items[0] else {
            panic!("expected block, got {:?}", items[0]);
        };
        assert_eq!(block.name, "foo");
        assert_eq!(
            block.body,
            vec![
                BlockLine::Word {
                    line: 4,
                    word: "osc".to_string(),
                    params: vec![("wave".to_string(), "saw".to_string())],
                    tap: None,
                },
                BlockLine::Word {
                    line: 5,
                    word: "dup".to_string(),
                    params: Vec::new(),
                    tap: None,
                },
                BlockLine::Word {
                    line: 6,
                    word: "gain".to_string(),
                    params: vec![("level".to_string(), "$amp".to_string())],
                    tap: None,
                },
            ]
        );
    }

    #[test]
    fn block_local_assignments_and_comments_do_not_end_the_block() {
        let items = parse("foo:\np=$pitch-12 q=2\n\n: sine\n").unwrap();
        // The blank line after the assignments ends the block.
        assert_eq!(items.len(), 3);
        let Item::Statement(Statement::Block(block)) = &items[0] else {
            panic!("expected block");
        };
        assert_eq!(
            block.body,
            vec![BlockLine::Assign {
                line: 2,
                assignments: vec![
                    ("p".to_string(), "$pitch-12".to_string()),
                    ("q".to_string(), "2".to_string()),
                ],
            }]
        );
        assert_eq!(items[1], Item::Separator);
    }

    #[test]
    fn blocks_reject_reserved_names_and_timing_bindings() {
        for name in ["sine", "osc", "bus", "dup", "delay"] {
            let err = parse(&format!("{name}:\nosc\n")).unwrap_err();
            assert!(
                err.message.contains("reserved word"),
                "{name}: {}",
                err.message
            );
        }
        let err = parse("foo:\nbpm=120\nosc\n").unwrap_err();
        assert!(err.message.contains("cannot be bound"), "{}", err.message);
        let err = parse("foo:\nog sub=1 step=1b\n").unwrap_err();
        assert!(err.message.contains("cannot be bound"), "{}", err.message);
        // `pitch` and `amp` are allowed as block-local helper names, and
        // built-in DSP words may use their own parameters such as `crush bits=8`.
        assert!(parse("foo:\npitch=1 amp=2\ncrush bits=8\nosc\n").is_ok());
        assert!(parse("foo:\nbits=8\nosc\n").is_err());
    }

    #[test]
    fn blocks_are_delimited_by_top_level_statements() {
        for source in [
            "foo:\n\n: sine\n",
            "foo:\n\n/\n",
            "foo:\n\nbar:\nosc\n",
            "foo:\n\n&s: 1\n",
            "foo:\n\n~e: adsr attack=0s:lin decay=0s:lin sustain=0 release=0s:lin\n",
            "foo:\n",
        ] {
            let err = parse(source).unwrap_err();
            assert!(
                err.message.contains("empty block definition"),
                "source {source:?}: {}",
                err.message
            );
        }
    }

    #[test]
    fn block_bodies_reject_commands_and_nested_headers() {
        assert!(parse("foo:\n: sine\n").is_err());
        assert!(parse("foo:\n&s: 1\n").is_err());
        assert!(parse("foo:\n~e: adsr attack=0s:lin\n").is_err());
        assert!(parse("foo:\nbar:\n").is_err());
    }

    #[test]
    fn sigiled_definitions_validate_names_and_bodies() {
        for source in [
            "&: 0123\n",
            "~: adsr attack=0s:lin\n",
            "&a b: 0123\n",
            "~a b: adsr\n",
        ] {
            let err = parse(source).unwrap_err();
            assert_eq!(err.line, Some(1), "source {source:?}");
        }
        let err = parse("~env: unknown a=1\n").unwrap_err();
        assert!(err.message.contains("unknown signal constructor"));
        let err = parse("~env:\n").unwrap_err();
        assert!(err.message.contains("empty signal declaration"));
        // Slot bodies are validated lazily when consumed.
        assert!(parse("&a: 0123\n").is_ok());
    }

    #[test]
    fn settings_values_may_contain_colons() {
        let items = parse("seg=0.1s:lin\na=1 seg=0.2s:exp\n").unwrap();
        assert_eq!(items.len(), 2);
        for item in &items {
            assert!(matches!(item, Item::Statement(Statement::Settings { .. })));
        }
        // A colon before the first `=` is still a colon definition.
        assert!(parse("a:1=2\n").is_err());
    }
}
