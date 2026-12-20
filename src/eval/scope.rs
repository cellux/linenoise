//! Variable scopes, lazy text expansion, and typed scalar evaluation.

use std::collections::HashMap;
use std::rc::Rc;

use crate::builtin;
use crate::error::{Error, Result};
use crate::expr;
use crate::params;
use crate::scale::{self, Scale};
use crate::util::{exact_int, is_identifier, scan_identifier};

/// A global variable binding: unevaluated source text and its source line.
#[derive(Debug, Clone)]
pub(crate) struct GlobalBinding {
    pub source: String,
    pub line: usize,
}

/// One command- or block-local binding. The captured scope is `parent`, the
/// chain that was visible immediately before this binding was installed, so a
/// binding's RHS never sees itself.
#[derive(Debug)]
pub(crate) struct LocalFrame {
    pub name: String,
    pub source: String,
    pub line: usize,
    pub parent: Option<Rc<LocalFrame>>,
}

/// A binding identity used for cycle detection. A local binding is identified
/// by its frame address so that a command-local override and the global binding
/// it shadows are distinct.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum VarKey {
    Local(*const LocalFrame),
    Global(String),
}

/// One frame of an active variable expansion, kept for cycle detection and
/// evaluation backtraces.
pub(crate) struct VarFrame {
    pub key: VarKey,
    pub name: String,
    pub line: usize,
}

/// A variable resolved through a scope chain, ready to be expanded.
pub(crate) struct FoundVar {
    pub key: VarKey,
    pub source: String,
    pub line: usize,
    pub captured: Option<Rc<LocalFrame>>,
}

/// Global variable table and scope-aware text expansion / scalar evaluation.
#[derive(Default)]
pub(crate) struct ScopeEnv {
    globals: HashMap<String, GlobalBinding>,
}

impl ScopeEnv {
    pub(crate) fn insert_global(&mut self, name: String, source: String, line: usize) {
        self.globals.insert(name, GlobalBinding { source, line });
    }

    pub(crate) fn lookup_var(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
    ) -> Option<FoundVar> {
        let mut frame = locals.cloned();
        while let Some(current) = frame {
            if current.name == name {
                return Some(FoundVar {
                    key: VarKey::Local(Rc::as_ptr(&current)),
                    source: current.source.clone(),
                    line: current.line,
                    captured: current.parent.clone(),
                });
            }
            frame = current.parent.clone();
        }
        self.globals.get(name).map(|global| FoundVar {
            key: VarKey::Global(name.to_string()),
            source: global.source.clone(),
            line: global.line,
            captured: locals.cloned(),
        })
    }

    pub(crate) fn binding_source(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
    ) -> Result<Option<(String, usize)>> {
        let Some(found) = self.lookup_var(name, locals) else {
            return Ok(None);
        };
        let mut stack = vec![VarFrame {
            key: found.key,
            name: name.to_string(),
            line: found.line,
        }];
        let expanded = self.expand(
            &found.source,
            found.line,
            found.captured.as_ref(),
            &mut stack,
        )?;
        Ok(Some((expanded, found.line)))
    }

    pub(crate) fn expand(
        &self,
        source: &str,
        use_line: usize,
        locals: Option<&Rc<LocalFrame>>,
        stack: &mut Vec<VarFrame>,
    ) -> Result<String> {
        let bytes = source.as_bytes();
        let mut out = String::with_capacity(source.len());
        let mut pos = 0;
        while pos < bytes.len() {
            if bytes[pos] != b'$' {
                let ch = source[pos..].chars().next().expect("valid utf-8");
                out.push(ch);
                pos += ch.len_utf8();
                continue;
            }
            // Braced forms `${name}` and `${name=default}` delimit the
            // identifier and allow a lazily evaluated default.
            if bytes.get(pos + 1) == Some(&b'{') {
                let (inner, next) = braced_span(source, pos, use_line, stack)?;
                let (name, default) = match inner.find('=') {
                    Some(equals) => (&inner[..equals], Some(&inner[equals + 1..])),
                    None => (inner, None),
                };
                if !is_identifier(name) {
                    return Err(trace_error(
                        use_line,
                        format!("invalid variable name '{}' in '${{...}}'", name),
                        stack,
                    ));
                }
                if default == Some("") {
                    return Err(trace_error(
                        use_line,
                        format!("empty default in '${{{}=...}}'", name),
                        stack,
                    ));
                }
                match default {
                    Some(default)
                        if self.lookup_var(name, locals).is_none()
                            && builtin::default_source(name).is_none() =>
                    {
                        let expanded = self.expand(default, use_line, locals, stack)?;
                        out.push_str(&expanded);
                    }
                    _ => out.push_str(&self.expand_name(name, use_line, locals, stack)?),
                }
                pos = next;
                continue;
            }
            let start = pos + 1;
            let end = scan_identifier(bytes, start).ok_or_else(|| {
                trace_error(use_line, "expected a variable name after '$'", stack)
            })?;
            let name = &source[start..end];
            out.push_str(&self.expand_name(name, use_line, locals, stack)?);
            pos = end;
        }
        Ok(out)
    }

    /// Expand one variable reference from the current scope chain.
    ///
    /// An unbound builtin name expands to its declared default, so a
    /// command-local override such as `step=$step*&s` sees the inherited value.
    /// Unbound names without a default are compile errors.
    fn expand_name(
        &self,
        name: &str,
        use_line: usize,
        locals: Option<&Rc<LocalFrame>>,
        stack: &mut Vec<VarFrame>,
    ) -> Result<String> {
        let Some(found) = self.lookup_var(name, locals) else {
            if let Some(default) = builtin::default_source(name) {
                return Ok(default.to_string());
            }
            return Err(trace_error(
                use_line,
                format!("undefined variable '${}'", name),
                stack,
            ));
        };
        if stack.iter().any(|frame| frame.key == found.key) {
            let mut frames: Vec<String> = stack
                .iter()
                .map(|frame| format!("${} (line {})", frame.name, frame.line))
                .collect();
            frames.push(format!("${} (line {})", name, found.line));
            return Err(Error::at(
                use_line,
                format!(
                    "circular variable reference '${}' (backtrace: {})",
                    name,
                    frames.join(" -> ")
                ),
            ));
        }
        stack.push(VarFrame {
            key: found.key.clone(),
            name: name.to_string(),
            line: found.line,
        });
        let expanded = self.expand(&found.source, found.line, found.captured.as_ref(), stack)?;
        stack.pop();
        Ok(expanded)
    }

    pub(crate) fn source_or_default(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(String, usize)> {
        match self.binding_source(name, locals)? {
            Some(found) => Ok(found),
            None => Ok((
                builtin::default_source(name)
                    .expect("every name passed here has a default")
                    .to_string(),
                fallback_line,
            )),
        }
    }

    pub(crate) fn eval_number(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(f64, usize)> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        Ok((parse_scalar(&source, line)?, line))
    }

    pub(crate) fn eval_integer(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(i64, usize)> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        let value = parse_scalar(&source, line)?;
        let integer = exact_int(value).ok_or_else(|| {
            Error::at(
                line,
                format!(
                    "'{}' must be an integer within the exactly representable range",
                    name
                ),
            )
        })?;
        Ok((integer, line))
    }

    pub(crate) fn eval_scale(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<Scale> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        scale::parse_scale(&source, line)
    }

    pub(crate) fn eval_root(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<f64> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        params::parse_root(&source, line)
    }

    pub(crate) fn output_settings(&self, fallback_line: usize) -> Result<(u32, u16, u16)> {
        let (sample_rate, sample_rate_line) = self.eval_integer("sr", None, fallback_line)?;
        if !(sample_rate > 0 && sample_rate <= u32::MAX as i64) {
            return Err(Error::at(sample_rate_line, "sr must be a positive integer"));
        }
        let (channels, channels_line) = self.eval_integer("ch", None, fallback_line)?;
        if channels != 1 && channels != 2 {
            return Err(Error::at(channels_line, "ch must be 1 or 2"));
        }
        let (bits, bits_line) = self.eval_integer("bits", None, fallback_line)?;
        if bits != 16 {
            return Err(Error::at(bits_line, "only bits=16 is supported"));
        }
        Ok((sample_rate as u32, channels as u16, bits as u16))
    }
}

/// Parse and evaluate a slot-free, rest-free scalar expression.
pub(crate) fn parse_scalar(source: &str, line: usize) -> Result<f64> {
    let expr = expr::parse_expr(source, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(
            line,
            "a sequence cannot be used where a scalar value is required",
        ));
    }
    expr::eval(&expr, line, &|_| None)?.ok_or_else(|| {
        Error::at(
            line,
            "a rest cannot be used where a scalar value is required",
        )
    })
}

/// Return the inner text of a `${...}` expansion and the index just past `}`.
///
/// `open` points at the `$`; braces nest so `${a=${b=1}}` scans as one span.
/// An unclosed `${` is a compile error at the referencing line.
fn braced_span<'a>(
    source: &'a str,
    open: usize,
    line: usize,
    stack: &[VarFrame],
) -> Result<(&'a str, usize)> {
    let bytes = source.as_bytes();
    let start = open + 2;
    let mut depth = 1i32;
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((&source[start..index], index + 1));
                }
            }
            _ => {}
        }
        index += 1;
    }
    Err(trace_error(line, "unclosed '${' variable expansion", stack))
}

/// Attach an evaluation backtrace to an expansion error.
fn trace_error(line: usize, message: impl Into<String>, stack: &[VarFrame]) -> Error {
    let mut message = message.into();
    if !stack.is_empty() {
        let frames: Vec<String> = stack
            .iter()
            .map(|frame| format!("${} (line {})", frame.name, frame.line))
            .collect();
        message.push_str(&format!(" (expanded through {})", frames.join(" -> ")));
    }
    Error::at(line, message)
}
