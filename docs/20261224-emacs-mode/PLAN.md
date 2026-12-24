# Linenoise Emacs Mode

## Goal

Add `emacs/linenoise.el`, a self-contained major mode named `linenoise-mode` for editing Linenoise `.ln` source files. The initial release is an editing aid only: its primary feature is grammar-based syntax highlighting. It does not need to interact with `lnc`, run scores, provide completion, or understand the identity of user-defined language objects.

## Requirements

- Associate `*.ln` files with `linenoise-mode` through `auto-mode-alist`.
- Rely on Emacs built-in facilities and APIs available in the latest Emacs; do not add an external parser or package dependency.
- Use logical-line-local highlighting: follow physical lines joined by an unescaped trailing backslash as one statement, but do not maintain semantic state across statements, block definitions, or earlier declarations.
- Determine highlighting from generic Linenoise grammar rather than lists of particular user-defined names or instances. In particular, do not treat names as known only because they happen to match names in the repository examples. Built-in words such as `osc` and `filter` are highlighted by their syntactic position, not by their built-in identity.
- Use standard Emacs faces, with distinct roles where practical, including:
  - comments, recognized only when `#` begins a physical line after optional whitespace;
  - structural markers and directives;
  - declaration sigils and declaration names;
  - command and block words;
  - parameter names and assignment operators;
  - variable, slot, signal, pattern, route, and tap references;
  - numeric and musical literals, including durations, pitches, and sequence values;
  - expression operators and punctuation.
- Handle the source constructs documented and implemented by the repository, including:
  - `#` comments;
  - settings and assignments such as `bpm=120`;
  - `~name:` signal declarations;
  - `&name:` sequence-slot declarations;
  - `%name:` pattern-block declarations and `: %name` calls;
  - `name:` stack/instrument block declarations;
  - `@name:` score-level bus declarations;
  - `:` commands, including optional command prefixes;
  - block-body words, parameters, signal expressions, feedback references, bus references, and tap suffixes;
  - `repeat N`, standalone `/`, and standalone `.` structural lines;
  - continuation backslashes;
  - dotted identifiers, `$` variable references, `&` slot references, `~` signal references, `%` pattern references, and `@` bus references;
  - arithmetic punctuation and literals such as decimal numbers, base-36 sequence characters, note/pitch forms, and time units.

## Implementation approach

1. Inspect the complete parser grammar in `src/score.rs`, `src/expr.rs`, `src/signal_expr.rs`, `src/params.rs`, and representative `.ln` examples to derive the generic lexical categories and avoid inventing syntax.
2. Implement `emacs/linenoise.el` as a conventional major mode using the latest Emacs APIs:
   - define a syntax table for comment handling and punctuation where appropriate, while ensuring `F#4` and similar note literals are not mistaken for comments;
   - define named faces or standard face mappings for the roles above;
   - implement grammar-oriented font-lock matchers/keywords that operate on complete logical lines formed by backslash continuations, without depending on declaration state;
   - do not use a fixed list of DSP or user-defined names: classify a word as a command/word from its line position, and classify names before `=` from their assignment/parameter position;
   - apply deterministic precedence: protect full-line comments first; then structural lines and declaration/command prefixes; then sigil-prefixed references and routing/tap forms; then declaration names, command words, and parameter/assignment names by position; then note, number, duration, decibel, and base-36 sequence literals; then operators and punctuation; finally use generic identifier highlighting as a fallback;
   - ensure nested `${...}` expressions, pipeline/slot `|` punctuation, routing expressions, and continuation markers do not cause accidental cross-line parsing.
3. Provide the mode’s user-facing setup: mode definition, `linenoise-mode` entry point, `auto-mode-alist` registration for `.ln`, and a suitable `provide` form.
4. Add `emacs/linenoise-test.el` with ERT tests. Tests should load the mode, verify `.ln` activation, run font-lock on representative logical lines, and assert faces for comments, declarations, command words, parameters, references, literals, operators, routing, taps, and structural markers. They should cover backslash continuations, ensure `F#4` is not treated as a comment, verify unknown names receive only position-based highlighting, and cover nested `${...}` expressions and pipeline/slot `|` punctuation. Tests must run without the Rust compiler or an audio device.
5. Validate both files with Emacs 30 batch loading and byte-compilation, run the ERT suite in batch mode, and manually compare highlighting against representative files under `examples/`, including multiline/continued constructs.
6. Document only the mode’s installation/use if the repository’s existing documentation conventions make that appropriate; keep the implementation centered on `emacs/linenoise.el` and `emacs/linenoise-test.el`.

## Acceptance criteria

- Opening any `.ln` file automatically selects `linenoise-mode`.
- Loading and byte-compiling the mode succeeds on the target latest Emacs without external dependencies.
- Representative source from the repository highlights all generic language categories listed above, including both top-level and block-body line forms.
- User-defined names are highlighted by their syntactic role, not by whether they appear in a hard-coded name table.
- Comments and structural tokens are not accidentally recolored as ordinary expressions.
- Highlighting follows backslash-joined logical lines but does not require a complete, valid score or knowledge of preceding declarations.
- Comments are recognized only at the beginning of a physical line, so sharps in note literals remain available for literal highlighting.
- Names such as `osc` and `filter` are not special-cased; equivalent syntactic positions receive equivalent highlighting.
- The documented ERT suite and Emacs batch checks provide a repeatable verification path for the mode.
