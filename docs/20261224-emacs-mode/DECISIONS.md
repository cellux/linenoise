# Decisions

This file records the durable design decisions that shape implementation across phases. Decisions remain in force until explicitly superseded; superseded decisions are retained and linked to their replacements. Progress belongs in `DIARY.md`, not here.

## D1 — Logical-line-local highlighting, never cross-statement state

`linenoise-mode` fontifies one folded logical line at a time. Physical lines
joined by an unescaped trailing backslash are folded exactly as `fold_lines`
folds them (a `\`+newline becomes one space), and the mode carries no state
across statements, block definitions, or earlier declarations. A word is a
command or block word because of its position on its own line, never because an
earlier line established a context.

Consequences:

- `font-lock-extend-region-functions` gains `linenoise--extend-region` so the
  region font-lock hands to the keyword machinery never splits a logical line.
- A single font-lock keyword matches a whole logical line with a function
  matcher (`linenoise--font-lock-matcher`) and applies all faces from one
  highlighter (`linenoise--fontify`). The highlighter returns `nil`, so the
  keyword engine adds no face of its own.

## D2 — Grammar, not a name table

Highlighting is derived from the generic grammar. The mode contains no list of
DSP words, signal constructors, waveform names, parameter names, or names from
the repository examples. `osc` and `filter` are classified by their syntactic
position, exactly like an unknown word in the same position; a user block named
`saw` is classified exactly like `osc`.

Position-based classification is what makes this possible:

- a word at a command or stage position (after `:`, after `|`, or as the first
  token of a block-body line) is a command/block word;
- a word before `=` is a parameter or assignment name;
- everything else in a value falls back to a generic identifier.

## D3 — Standard font-lock faces, one per role

Superseded by D6 for reference faces only; the command/block-word row stands.

The mode uses standard font-lock faces directly:

| Role | Face |
| --- | --- |
| Comments | `font-lock-comment-face` |
| Structural markers and directives (`/`, `.`, `repeat`, continuation `\`) | `font-lock-keyword-face` |
| Declaration sigils and header colons (`~`, `&`, `%`, `@`, `:`) | `font-lock-keyword-face` |
| Declaration names | `font-lock-function-name-face` |
| Command and block words (including signal constructors) | `font-lock-builtin-face` |
| Parameter/assignment names | `font-lock-variable-name-face` |
| Assignment operator and expression punctuation | `font-lock-negation-char-face` |
| References (`$`, `&`, `~`, `%`, `@`, `>name`, `>>name`, `<name`) | `font-lock-preprocessor-face` |
| Numeric, duration, decibel, note, and sequence literals | `font-lock-constant-face` |
| Generic identifier fallback | `font-lock-variable-name-face` |

## D4 — Comments are positional; `#` is punctuation

A comment begins at a `#` that is the first non-whitespace character of a
physical line, matching the parser. `#` is punctuation in
`linenoise-mode-syntax-table`, and the mode does not use syntactic fontification
for comments; `linenoise--comment-ranges` finds comment spans and the folded
text replaces them with spaces. Consequently a sharp in `F#4`, `C#4`, or `Db4`
is part of a literal and is never mistaken for a comment.

## D5 — Bounded value scanning

Value expressions are scanned to a caller-supplied end index. Array-slot
contents are classified one complete whitespace/`|`-delimited token at a time so
a sustain `-` or a rest `.` is not swallowed by the value scanner, while compact
sequence slots are classified character by character. Nested `${...}` defaults
are scanned with brace-depth tracking (`linenoise--match-brace`,
`linenoise--top-equals`).

## D6 — A name keeps its face at definition and use, except block invocations

Within one namespace, a name must look the same wherever it appears, so it is
not recolored on the basis of whether the current line declares it or references
it.  The sigil or suffix stays structural; only the identifier is unified.

- Declaration names and reference identifiers for signals (`~`), slots (`&`),
  patterns (`%`), and buses (`@`) use `font-lock-function-name-face`, so `~env:`
  matches `~env`, and likewise for `&`, `%`, and `@`.
- The sigil of a reference (`~`, `&`, `%`, `@`, `$`, `>`, `>>`, `<`) uses
  `font-lock-keyword-face`, matching the declaration sigils of D3.
- Variables (`$name`), tap/feedback identifiers (`>name`, `>>name`, `<name>`),
  assignment names, and parameter names use `font-lock-variable-name-face`, so
  `x=` matches `$x` and `>raw` matches `$raw`.  A tap is read back as `$name`,
  so it must share the variable face.
- Command and block words -- a stage word after `:` or `|`, or the first word of
  a block-body line -- use `font-lock-builtin-face`, and so do signal
  constructors (`env`, `adsr`, `slide`, `lfo`, `ramp`).  This keeps a block
  declaration (`pluck:`) visually distinct from the stage words in its body
  (`osc`).

Stack-block declarations are deliberately **not** unified with their
invocations.  `: bass` and `: osc` occupy the same stage-word position, and a
user block cannot be distinguished from a built-in command without a name
table, which D2 forbids.  Block declarations therefore use
`font-lock-function-name-face` while every stage word uses
`font-lock-builtin-face`.  This is the one place where definition and use differ
by design; `font-lock-preprocessor-face` is no longer used anywhere.
