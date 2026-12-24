# Diary

This file is an append-only log of completed implementation work. Every entry shall contain a timestamp, and earlier entries must never be edited. Pending work is tracked in the single `HANDOFF` section at the end of this file, which is updated before every context flush.

## 2026-12-24T23:10:36Z — Emacs mode implemented

Implemented all phases of `PLAN.md`; design rationale is in `DECISIONS.md`.

- `emacs/linenoise.el` (new): a self-contained major mode `linenoise-mode`
  built on `prog-mode`, registered for `\\.ln\\'` in `auto-mode-alist`.
  - Logical-line helpers (`linenoise--continues-p`,
    `linenoise--logical-line-start`, `linenoise--logical-line-end`) and a
    `font-lock-extend-region-functions` hook keep font-lock regions aligned to
    backslash-joined statements.
  - A single whole-logical-line matcher and highlighter
    (`linenoise--font-lock-matcher`, `linenoise--fontify`) applies all faces,
    so precedence is fully controlled by the mode.
  - The grammar is implemented directly: comments, structural markers,
    declarations (`~`, `&`, `%`, `@`, bare `name:`), commands with optional
    prefixes and `|` pipelines, block-body words, parameters and `=`, sigil
    references, taps and feedback, bus routing and sends, literals
    (decimals, `1/4b`/`250ms`/`db`, note spellings, base-36 slots), array
    slots, and operators.
  - No list of DSP or user-defined names: words are classified by syntactic
    position, matching `DECISIONS.md` D2.
  - Standard font-lock faces are used per role, matching D3.
- `emacs/linenoise-test.el` (new): 29 ERT tests covering activation, comments,
  `F#4`, declarations, command/block words, parameters, references, taps,
  feedback, routing, literals, barlines and `||`, array slots, structural
  markers, operators, pipelines, continuations, nested `${...}`, and
  position-based classification. They run without the Rust compiler or an
  audio device.
- `README.md`: added an "Emacs mode" section with installation/use and the
  batch ERT command.
- Validation: `linenoise.el` and `linenoise-test.el` byte-compile warning-free
  under GNU Emacs 30.1; `ert-run-tests-batch-and-exit` reports 29/29 passing;
  every `examples/*.ln` fontifies without error.

## 2026-12-24T23:21:00Z — Definition/use face consistency (D6)

User feedback: a name such as `~env` changed color between its declaration and
its use.  Applied `DECISIONS.md` D6, which unifies the face of a name across
definition and use while keeping the sigil structural.

- `emacs/linenoise.el`:
  - `linenoise--fontify-sigil-ref` (`&`, `@`, `%`) and
    `linenoise--fontify-tilde` now face the sigil `font-lock-keyword-face` and
    the identifier
    `font-lock-function-name-face`, instead of the whole token as preprocessor.
  - `linenoise--fontify-dollar` faces `$`/`${`/`}` as keyword and the identifier
    as `font-lock-variable-name-face`, matching `NAME=` assignment names.
  - `linenoise--fontify-greater` / `linenoise--fontify-less` face `>`/`>>`/`<`
    as keyword and tap/feedback identifiers as `font-lock-variable-name-face`,
    matching how a tap is read back as `$name`; routed `@bus` keeps a keyword
    `@` and a function-name bus name.
  - Command/block stage words (`linenoise--fontify-body`,
    `linenoise--fontify-word-line`) keep `font-lock-builtin-face`, as do signal
    constructors (`env`, `lfo`, ...).  A block declaration therefore stays
    distinct from the stage words in its body (`pluck:` vs `osc`); this is the
    one deliberate exception to definition/use parity (see D6).
  - `font-lock-preprocessor-face` is no longer used.
- `emacs/linenoise-test.el`: updated the reference/command-word assertions and
  added `linenoise-test-names-keep-their-face-when-used` (signals, slots,
  pattern blocks, buses, variables, taps) plus
  `linenoise-test-block-name-differs-from-stage-word`.  The suite is now 33
  tests.
- Validation: byte-compilation warning-free; `ert-run-tests-batch-and-exit`
  reports 33/33 passing; all 35 `examples/*.ln` still fontify without error.

## HANDOFF

None. All phases in `PHASES.md` are `DONE`.
