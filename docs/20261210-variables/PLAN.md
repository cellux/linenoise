# Typed variables, scoped bindings, and unified score settings

## 1. Objective

Unify LineNoise settings, command parameters, and user-defined variables around a typed, scope-aware variable model. Global assignments and command-local assignments use the same `NAME=VALUE` syntax, while the runtime maintains a builtin registry describing known names, types, defaults, and scope policy.

The language gains chained scopes, deferred expression evaluation, variable references using `$NAME`, and a separate slot namespace referenced with `&NAME`. Existing score, pattern, selection, synthesis, output, playback, and watch-mode behavior remains unchanged except where required to route settings and command parameters through the new variable model.

This milestone intentionally does not add named command abstractions; the scope representation should make those future extensions possible.

## 2. User-visible behavior

### Names and namespaces

Variable and slot names are non-empty, case-sensitive identifiers matching:

```text
[A-Za-z0-9_]+
```

The previous four-character restriction is removed. Variables and slots may have the same spelling because they are separate namespaces.

- `$NAME` references a variable through the current scope chain.
- `&NAME` references a slot in the global slot namespace.
- The old `$NAME` slot-reference syntax is removed; existing scores and examples are migrated to `&NAME`.
- Slot values remain base-36 strings using only `0-9` and lowercase `a-z`. Their runtime type is `Sequence`; the sequence elements are the existing base-36 integer values and retain existing cycling/holding behavior, including the trailing `|` marker.

### Global assignments and slots

Global assignments continue to use whitespace-separated `NAME=VALUE` bindings:

```text
bpm=120 step=1b theme=bright
```

Values are whitespace-free. Arbitrary names are allowed and store unevaluated string expressions. Global variables may be redefined any number of times. Multiple assignments on one line are processed left-to-right, so later bindings on that line replace earlier ones.

Global assignments and slot definitions are allowed only before an open pattern or after a blank-line pattern boundary, preserving the existing structural rule. Slot definitions retain the form:

```text
melody: 0123|
```

Slots are global-only, may be redefined globally, and are not affected by variable scope lookup. A variable and slot with the same name may coexist.

Global variable expressions remain dynamically evaluated at the point where they are needed. Thus:

```text
x=1
y=$x
x=2
```

causes `$y` to resolve through the current scope and see the current value of `x` when `y` is used. Unused invalid or unresolved global values do not fail until needed.

### Command-local scope

Every command invocation receives a fresh local scope chained to the current global scope. All `NAME=VALUE` bindings in a command are accepted as local variables, including helper variables not consumed directly by the generator. Local variables disappear after the command.

Command bindings are processed left-to-right:

```text
: sine base=C4 offset=7 pitch=$base+$offset
```

A binding's RHS captures the scope visible immediately before that binding is installed, but remains unevaluated until it is needed. This makes inherited-value overrides work without self-reference:

```text
amp=0.8
: sine amp=$amp/2
```

The local `amp` RHS captures the inherited global scope, while later bindings can refer to earlier local bindings. Duplicate names in one command invocation are errors. Circular references and unresolved references are errors when evaluated, with an evaluation backtrace where possible.

Command-local bindings override visible global variables. Scope-policy violations are rejected when bindings are created:

- `sr`, `ch`, and `bits` cannot be bound in a command;
- `pitch` and `degree` cannot be bound globally.

### Command prefixes

The existing command-prefix mechanism remains for slots only, with no length limit. A prefix must be adjacent to the initial colon and separated from the command name by whitespace:

```text
:A_ sine pitch=&melody
: sine pitch=&A_melody
```

These forms refer to the same exact slot name, `A_melody`. A prefixed slot reference uses only the concatenated name; it never falls back to the unprefixed name. Prefixes do not alter variable lookup. A no-prefix command is written with whitespace after the colon (`: sine ...`).

### Builtin variables and types

The runtime has this initial exhaustive builtin registry:

| Name | Type | Scope policy | Initial/default behavior |
|---|---|---|---|
| `bpm` | number | global or local | `120` |
| `step` | duration | global or local | `1b` |
| `sr` | integer | global-only | `48000` |
| `ch` | integer | global-only | `2` |
| `bits` | integer | global-only | `16` |
| `scale` | scale | global or local | `major` |
| `root` | pitch | global or local | `C4` |
| `mode` | integer | global or local | `0` |
| `pitch` | pitch | local-only | unbound; command fallback is `A4` |
| `degree` | integer | local-only | unbound; mutually exclusive with `pitch` |
| `transpose` | number | global or local | `0` |
| `amp` | number | global or local | `1` |
| `dur` | number | global or local | `1` |

`dur` remains a unitless multiplier of the current `step`; it is not renamed. `step` remains a duration value such as `1b` or `0.5s`.

Builtin values are type-checked when needed. Domain checks remain separate from type checks: for example, `ch` is an integer but must still be `1` or `2`, and amplitude/range rules remain renderer semantics. `pitch` and `degree` are both local-only and are an error when explicitly bound together in one command. If neither is bound, the existing implicit `A4` behavior is preserved.

Unknown variable names have type `string` and store unevaluated, whitespace-free source text. When used in a typed context, the text is expanded and parsed/coerced at the point of use. Meaningful conversions are allowed, including integer to number, exact number to integer, and string parsing into an expected typed value. Sequence compatibility is handled separately from scalar builtin types.

### Sequences in expressions

Sequences remain definable only through slot definitions. A slot has runtime type `Sequence`, not an `X-or-sequence` variant of every builtin type. Sequence references may occur in ordinary expressions and arithmetic:

```text
amp=&levels/2
degree=&melody+$offset
dur=&durations/16
```

Arithmetic on sequences is element-wise, using the existing cycling and terminal-holding rules. Scalar values broadcast across sequence elements, and `Rest` propagates through arithmetic. Parameter-specific conversions remain unchanged: pitch slots provide pitch offsets, degree slots provide integer degrees, transpose slots provide semitone numbers, amp slots map base-36 values to `0.0..1.0`, and duration slots provide numeric multipliers. Sequence dependencies reached through recursively expanded variables should contribute to command length just as direct slot references do.

### Evaluation and diagnostics

Arbitrary variable values use recursive textual expansion rather than a new typed expression AST. `$NAME` references are expanded recursively into their stored source text, without automatically adding parentheses; operator precedence therefore follows the resulting expanded text. `&SLOT` references remain sequence operands in the expanded expression and are not replaced with the raw slot string. The expanded source is then passed to the existing or type-specific parser for the consuming builtin.

Global bindings remain dynamically evaluated at the point of use. Command-local bindings are processed left-to-right and each RHS captures the scope visible immediately before that binding is installed; the captured source remains unevaluated until needed. This shared binding model supports inherited-value overrides, earlier local helpers, recursive expansion, and future abstraction scopes.

Evaluation tracks an active variable stack to detect cycles and preserves the source lines traversed by expansion. Diagnostics should report the failing use site plus an evaluation backtrace of assignment/reference lines when available. Undefined variables, undefined slots, malformed expansions, and type/domain failures are reported only when the containing value is needed. There is no explicit user type-annotation syntax in this milestone.

`Rest` is a distinct runtime/control value rather than an optional form of every scalar type. It may be produced by `.` in a value or sequence and is accepted by pitch, degree, and transpose, maps to zero for amp, propagates through sequence arithmetic, and is rejected for dur. `Sequence` contains base-36 integer elements or `Rest` elements.

## 3. Existing behavior to preserve

- Score processing remains top-to-bottom, with mutable global state across patterns.
- Global assignments and slot definitions retain the existing pattern-boundary restrictions.
- Patterns, selections, pattern fill, variable note durations, and watch mode retain their current semantics.
- `bpm`, `step`, `scale`, `root`, and `mode` snapshots affect only commands prepared after their relevant state is visible. Command-local overrides of those values affect only that command.
- `sr`, `ch`, and `bits` remain fixed global output configuration and retain their existing validation and atomic output behavior.
- Existing pitch, degree, transpose, amp, and duration calculations retain their parameter-specific conversions, rests, timing, phase continuity, and range checks.
- WAV output, playback, cancellable watch playback, CLI forms, selections, and hardware-independent tests remain unchanged apart from the new reference syntax and variable dispatch.

## 4. Proposed architecture

### Scope and binding model

Introduce a reusable scope/environment abstraction with a parent pointer and bindings keyed by case-sensitive identifier. A binding stores the source expression plus the scope policy needed for its evaluation. Global bindings use dynamic lookup at use time; command-local bindings capture the parent scope that existed immediately before installation. The same resolver, cycle detector, type checker, and evaluation stack should be shared by both kinds of binding where practical.

Keep slots in a separate global namespace. Slot lookup accepts an optional command prefix and performs exact concatenation before looking up the sequence. Variable lookup never applies prefixes.

Centralize builtin metadata in a registry containing name, type, scope policy, default/provider, and any parser/domain hooks. This registry replaces scattered special cases for settings and command parameters. Enforce scope policy at binding creation, and defer type/domain validation until a builtin is consumed.

### Parsing

Update identifier parsing, assignment parsing, slot parsing, command parsing, and expression lexing to use `[A-Za-z0-9_]+`. Preserve whitespace-free assignment values and left-to-right multiple assignments. Change expression references from `$NAME` to `$NAME` for variables and add `&NAME` for slots. Expand command-prefix parsing to unrestricted identifier prefixes with no whitespace after `:` and required whitespace before the command name.

All command arguments should first be parsed as bindings. Generator preparation then reads the builtin bindings it supports and leaves arbitrary helper bindings available through the command scope. Command bindings are processed left-to-right, with each RHS capturing the pre-binding scope. Reject duplicate command bindings and unsupported scope-policy assignments while retaining unknown-command and malformed-parameter diagnostics. An unprefixed command requires whitespace after `:` (`: sine`); a prefix is adjacent to `:` and is followed by whitespace and the command (`:A_ sine`).

### Typed evaluation

Typed consumers expand their source text first, then request a value of an expected builtin type. Implement the initial conversion rules explicitly:

- integer to number is allowed;
- an exact number to integer is allowed;
- a duration must use the existing `b` or `s` unit syntax;
- arbitrary expanded text may be parsed as the expected type only when that parser accepts it;
- `Sequence` is converted through the existing parameter-specific rules;
- pitch/scale values are not formatted back into strings.

Keep domain checks in evaluator/rendering code rather than embedding score-specific constraints in primitive type definitions. Represent sequence evaluation using the existing slot semantics and add element-wise arithmetic/broadcasting without introducing separate `pitch-sequence`, `number-sequence`, or similar builtin types. Preserve sequence length discovery through direct and indirect variable references, cycling, holding, and command-duration participation.

### Evaluator integration

Initialize the global environment with the builtin defaults that are actual global values; keep `pitch` and `degree` unbound and apply the implicit `A4` fallback when neither is locally present. Replace direct timing/settings fields and command-parameter maps with lookups through the environment while retaining evaluator ownership of pattern state and output invariants.

At command preparation:

1. create a fresh local scope chained to the current global scope;
2. process command bindings left-to-right, capturing the pre-binding parent scope for each RHS;
3. resolve command timing, scale/root/mode, pitch source, transpose, amp, and duration through the typed environment;
4. reject explicit local `pitch` plus `degree` together;
5. collect direct and indirect sequence dependencies for command length;
6. preserve existing prepared-command, pattern-fill, selection, synthesis, and logical-time behavior.

Global assignment execution should update the global environment left-to-right without eagerly evaluating deferred RHS expressions. Commands resolve globals dynamically at their preparation/use point; already prepared/rendered commands are unaffected by later global changes.

### Migration and documentation

Migrate all examples, README snippets, tests, and source fixtures from `$slot` to `&slot`; backward compatibility for the old slot syntax is not required. Document `$` variable references, `&` slot references, scopes, builtin types/policies/defaults, recursive textual expansion without automatic parentheses, left-to-right command bindings, sequence arithmetic, `Rest`, prefix behavior, and evaluation backtraces. Record durable choices in `DECISIONS.md` after review.

## 5. Testing strategy

### Namespaces and parser

Test the identifier grammar for arbitrary length, digits at the beginning, underscores, uppercase/lowercase distinction, empty-name rejection, whitespace-free values, multiple assignments, left-to-right global assignments, and command-prefix syntax with and without whitespace.

Test `$NAME` variable references, `&NAME` slot references, exact prefixed slot concatenation, no unprefixed fallback, coexistence of same-named variables and slots, removal of old `$slot` syntax, slot lowercase base-36 validation, and unrestricted slot names.

### Scope and binding behavior

Test global redefinition across lines and within one line, command-local freshness and disposal, global-to-local overrides, left-to-right local helper bindings, pre-binding scope capture for local RHS values, dynamic global evaluation, local-only/global-only policy errors, duplicate command bindings, undefined references, circular references, and indirect variable chains.

Test evaluation backtraces for nested references and cycles, including source lines for the use site and each traversed binding where available. Confirm unused invalid values do not fail until consumed.

### Builtin types and domains

Test the complete builtin registry, defaults, scope policies, typed parsing, meaningful scalar conversions, exact integer requirements, duration parsing, pitch/root/scale parsing, and separate domain validation for `sr`, `ch`, `bits`, `mode`, amplitude, duration, MIDI range, and existing render constraints. Preserve the special output-setting rules: `sr`, `ch`, and `bits` are each assignable at most once, before the first slot or command, and never in a command scope.

Test that global-only output settings cannot be command-local and local-only `pitch`/`degree` cannot be global, with errors at binding creation. Test explicit local `pitch` plus `degree` rejection and implicit `A4` when neither is bound.

### Sequences and expressions

Test Sequence arithmetic with scalars and multiple sequences, broadcasting, cycling, terminal holding, `Rest` propagation, direct and indirect slot references, sequence dependency length discovery, and the existing parameter-specific conversions for pitch, degree, transpose, amp, and dur. Confirm no direct sequence assignment syntax or explicit type-annotation syntax is introduced.

### Regression and integration

Update every existing score and test fixture to use `&` for slot references. Preserve tests for patterns, fills, selections, durations, scales, atomic WAV output, playback dispatch, watch mode, and CLI behavior. Add end-to-end coverage proving old score semantics remain unchanged after syntax migration and that command-local timing/scale overrides affect only the intended command.

Run formatting, linting, the complete unit/integration/CLI suite, and the existing WAV/playback/watch smoke checks where available. Normal automated tests remain hardware-independent.

## 6. Implementation sequence

1. Add the target-level design types and builtin metadata registry, with identifier and assignment grammar tests.
2. Introduce chained scopes, deferred bindings, global dynamic lookup, command-local pre-binding capture, cycle detection, and evaluation-stack diagnostics.
3. Split variable and slot references into `$NAME` and `&NAME`; update slot parsing, unrestricted names, prefixes, and all fixtures.
4. Refactor settings and command parameter parsing so global assignments and command bindings use the shared environment, including scope-policy enforcement and defaults.
5. Add typed evaluation, scalar conversions, domain hooks, local-only pitch/degree selection, and command-local overrides.
6. Integrate Sequence references and element-wise arithmetic with direct/indirect dependency and length discovery while preserving parameter-specific conversions.
7. Run focused evaluator/parser tests, then update pattern, duration, selection, output, playback, and watch integration paths and tests.
8. Update README, examples, and migration documentation; record decisions and implementation progress.
9. Run formatting, linting, all tests, and manual smoke checks.

## 7. Completion criteria

The change is complete when:

- Variables use `[A-Za-z0-9_]+`, are case-sensitive, scoped, deferred, and referenced with `$NAME`.
- Slots remain global `Sequence` values, are referenced with `&NAME`, retain lowercase base-36 contents, and support unrestricted prefixed names.
- Global settings and variables use the shared assignment model, while global-only and local-only builtin policies are enforced.
- Command bindings are arbitrary, fresh, left-to-right local scopes with pre-binding RHS capture; duplicate names and cycles produce clear diagnostics.
- The builtin registry is exhaustive for the current language and enforces types at use while keeping domain validation separate.
- Sequence arithmetic, indirect sequence references, cycling/holding, command lengths, and parameter-specific conversions remain correct.
- Existing pattern, selection, duration, rendering, WAV, playback, watch, and atomic-output behavior remains intact after `$slot` to `&slot` migration.
- Evaluation errors include useful source context and a backtrace when deferred references are involved.
- Formatting, linting, unit tests, integration tests, and CLI regression tests pass without requiring audio hardware.
