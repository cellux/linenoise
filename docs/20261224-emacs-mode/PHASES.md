# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently testable phases. Completed phases are never rewritten; progress belongs in `DIARY.md`, while enduring design decisions belong to `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## Phase 1 — Derive the generic lexical categories — DONE

- Inspect the parser in `src/score.rs`, `src/expr.rs`, `src/signal_expr.rs`,
  `src/params.rs`, and `src/util.rs`, plus representative `examples/*.ln`.
- Fix the generic categories: comments; structural markers (`/`, `.`,
  `repeat`); declaration sigils and names (`~`, `&`, `%`, `@`, bare `name:`);
  command and stage words; `NAME=VALUE` parameters and `=`; references
  (`$`, `&`, `~`, `%`, `@`, `>name`, `>>name`, `<name`); literals (decimals,
  base-36 sequence values, note/pitch spellings, `b`/`s`/`ms`/`hz`, `db`);
  and punctuation/operators.
- Confirm the fold rule for unescaped trailing backslashes and that comment
  lines never continue.

## Phase 2 — Mode skeleton and logical-line machinery — DONE

- Add `emacs/linenoise.el` with `define-derived-mode linenoise-mode` on
  `prog-mode`, a benign syntax table (`#` is punctuation, not a comment
  starter), and `auto-mode-alist` registration for `\\.ln\\'`.
- Implement logical-line helpers (`linenoise--logical-line-start`,
  `linenoise--logical-line-end`, `linenoise--continues-p`) and a
  `font-lock-extend-region-functions` hook so font-lock regions always align to
  logical lines.
- Implement a single whole-logical-line matcher
  (`linenoise--font-lock-matcher`) that skips blank lines and leaves the region
  matched for the highlighter.

## Phase 3 — Grammar-based highlighting — DONE

- Implement the highlighter `linenoise--fontify` with deterministic
  precedence: comments first; then structural markers, commands, and
  declarations; then sigil references, routing, and taps; then position-based
  words, parameters, and assignment operators; then literals; then operators;
  then generic identifiers.
- Fold `\`+newline to a space so a statement is classified as one logical line,
  and map folded indices back to buffer positions for `put-text-property`.
- Implement bounded value scanning (`linenoise--fontify-value` and helpers),
  nested `${...}` bindings (`linenoise--top-equals`), array slots classified
  token by token, and compact sequence slots classified character by character.
- Keep out of the mode any list of DSP or user-defined names.

## Phase 4 — ERT test suite — DONE

- Add `emacs/linenoise-test.el`, runnable without the Rust compiler or an audio
  device, covering: `.ln` activation, comments, `F#4` not a comment, every
  declaration form, command and block words, parameters/`=`, references, taps,
  feedback, routing, literals, barlines and `||`, array slots, structural
  markers, operators, pipelines, continuations, nested `${...}`, and
  position-based classification of unknown names.

## Phase 5 — Batch validation and documentation — DONE

- Byte-compile `emacs/linenoise.el` and `emacs/linenoise-test.el` under Emacs
  30 with no warnings, run the ERT suite, and fontify every `examples/*.ln`
  without error.
- Document installation and use in `README.md` and record the milestone's
  decisions in `DECISIONS.md`.

## Phase 6 — Definition/use face consistency — DONE

`DECISIONS.md` D6.

- Face a reference's sigil (`~`, `&`, `%`, `@`, `$`, `>`, `>>`, `<`) as
  `font-lock-keyword-face` and its identifier with the same face used at the
  declaration, so a name no longer changes color between `~env:` and `~env`.
- Unify `$name` with `NAME=` and tap/feedback identifiers, while keeping
  command/block words and signal constructors `font-lock-builtin-face` so a
  block declaration stays distinct from the stage words in its body.
- Update the ERT assertions; assert declaration/use parity for signals, slots,
  patterns, buses, variables, and taps, and assert that a block declaration
  and a stage word are deliberately different.
