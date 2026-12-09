# Score selection implementation plan

## 1. Objective

Extend the score language so a user can audition or render only a source-selected portion of a score. Standalone `/` and `.` lines act as moving goalposts around the section currently being worked on. The feature applies equally to default audio playback and explicit WAV output.

The existing score language, pattern semantics, global settings, synthesis, timing, validation, atomic WAV behavior, playback behavior, and CLI remain unchanged when no selection markers are present.

## 2. User-visible behavior

### Selection markers

Recognize `/` and `.` only when, after trimming surrounding whitespace, the complete source line is exactly one marker. Marker lines are structural and are not rendered as commands.

- The first `/` starts the selected interval. Audio before it is discarded.
- Each later `/` before a terminating `.` moves the selection start forward. Audio already selected since the previous `/` is discarded, allowing the composer to advance the audition window piece by piece.
- The first `.` after the current (last) `/` ends the selected interval. Source after that `.` is irrelevant and is not parsed or validated.
- If one or more `/` markers appear without a later `.`, selection continues from the last `/` through the end of the file.
- If no `/` is present, the first `.` truncates the score; the prefix before it is selected.
- If neither marker appears, the entire score is selected, preserving current behavior.
- The effective interval is from the last `/` before the terminating `.` (or end-of-file) to that `.` (or end-of-file).
- An empty selected interval, including `/` immediately followed by `.`, produces a valid empty render.

Markers implicitly commit any open pattern. They can therefore occur directly before or after command lines without requiring a blank separator. Commands on either side of a marker belong to different patterns. Blank-line and comment behavior remains unchanged otherwise: blank lines commit patterns, while comment-only lines do not.

### State and timing

The score is processed in two conceptual passes:

1. Parse and compile the relevant source prefix into an intermediate interval representation, retaining only information needed to establish state and render the selected interval.
2. Render only the selected intervals.

Declarations and slot definitions before the effective (last) `/` are processed when needed to establish the state at the final selection point, but audio from commands and patterns before that point is discarded. If a later `/` moves the goalpost, any previously collected selected patterns and elapsed render time are discarded as well; mutable score state is not reset, so the latest slot definitions, `bpm`, `step`, `scale`, `root`, and `mode` remain available for the eventual selected interval. Declarations, slot definitions, and commands after the effective `/` and before the terminating `.` are processed normally. The selected audio begins at time zero: discarded pre-selection pattern duration does not advance the rendered score clock.

When a selection is active, parsing and validation proceed through the selected endpoint. A syntax or structural error in that processed portion fails the command with a diagnostic. Once the first terminating `.` is encountered, parsing stops; syntax errors after it are not reported. If selection runs to end-of-file, the entire remaining source is processed.

The existing pattern rules remain in force within the retained interval:

- Commands in one pattern begin concurrently.
- A blank line or marker commits the current pattern.
- A pattern's logical duration is the maximum duration of its commands.
- Sequential patterns are placed on a continuous logical-time grid.
- Global declarations and slot definitions are allowed only outside an open pattern, and persist across pattern boundaries.
- Existing `sr`, `ch`, and `bits` declaration restrictions remain enforced.

The interval representation must preserve enough information to distinguish setup state from renderable patterns and must permit selection placement to restart at logical time zero without rendering or accumulating discarded audio.

## 3. Proposed architecture

### Boundary-aware parsing

Extend the score parser's item stream, currently used for blank-line pattern boundaries, with explicit selection marker items such as `Item::SelectionStart` and `Item::SelectionEnd` (or an equivalent representation). Preserve source line numbers for diagnostics.

The parser/evaluator state machine should recognize marker lines before ordinary statement parsing:

- A start marker commits an open pattern, discards any previously collected selected patterns, transitions the evaluator's selection start to the current source position, and resets the selected render timeline.
- An end marker commits the open pattern, finalizes the selection from the most recent start marker (or the file beginning when there was no start marker), and signals the parser to stop consuming source.
- Every start marker before the first end marker moves the selection goalpost; only the interval after the most recent start marker remains renderable.
- With no start marker, an end marker commits the current pattern and finalizes selection of the prefix.
- With no markers, use the existing full-score path.

The implementation should avoid treating marker syntax as a command, setting, slot definition, or comment. A marker within a source line or a line containing additional tokens remains subject to the existing grammar and is not a selection marker.

### Intermediate representation and two-pass boundary

Introduce the smallest useful intermediate representation between parsing/evaluation and synthesis. It should retain:

- validated global state changes and slot definitions needed before and inside the selected interval;
- source line information for diagnostics;
- committed renderable patterns, each with its existing pattern-local commands, rendered/logical-duration metadata as appropriate, and the global state snapshot needed to render it;
- enough ordering information to preserve sequential pattern placement.

The preferred design is to separate state preparation from audio rendering rather than render-and-discard. Commands and patterns before the selection are evaluated only to the extent necessary to validate structure and establish mutable score state; their audio buffers are never generated. Selected patterns are compiled into the intermediate form and rendered once after selection has been determined. This avoids spending synthesis time on discarded score sections.

The implementation may keep the existing evaluator as the semantic owner, but it should introduce an explicit selection mode/state and a clear boundary where discarded patterns are not sent to the synthesizer. Avoid changing the existing render API or output paths more than necessary.

### Selection and logical time

For the selected interval, initialize the score-level logical clock and final mix as empty/zero at the selection start. The first retained pattern is placed at sample zero. Subsequent retained patterns use the existing continuous logical-time placement rules. Pre-selection patterns do not affect either the logical clock or final mix.

If the selected interval contains declarations but no commands, finish with the existing empty-render behavior. If an end marker occurs while a pattern is open, commit that pattern into the selected representation before finalizing.

### Output integration

The final selected render should flow through the existing dispatch unchanged:

- `-o OUTPUTFILE` writes only the selected render to the exact requested path, retaining atomic replacement and WAV encoding semantics.
- Without `-o`, only the selected render is sent to the existing playback boundary.
- Empty renders follow the existing render/output behavior unless current code requires a narrowly documented adjustment.

No new CLI option is required; selection is expressed in the score source.

## 4. Testing strategy

### Parser and marker tests

Add tests for:

- exact standalone `/` and `.` recognition with surrounding whitespace;
- marker lines not becoming commands or declarations;
- lines containing extra text not being treated as markers;
- blank-line and comment interaction around markers;
- marker commits without an intervening blank line;
- first and repeated `/` behavior, including moving the selection start and discarding previously selected patterns;
- `/` without `.` selecting through end-of-file;
- `.` without `/` selecting the prefix;
- neither marker preserving full-score behavior;
- stopping parsing at the first terminating `.`;
- ignoring syntax errors after a terminating `.`;
- diagnostics for malformed content before or within the selected interval.

### State and rendering tests

Add focused tests verifying:

- pre-`/` audio is discarded;
- pre-`/` slot definitions and global settings affect selected commands;
- a later `/` discards audio and elapsed render time collected since the previous goalpost without resetting score state;
- selected audio starts at time zero and does not inherit discarded pattern duration;
- declarations and slots inside the selected region affect later selected patterns;
- marker boundaries split patterns and selected commands on either side are not mixed;
- commands within a selected pattern remain concurrent;
- sequential selected patterns retain continuous logical-time placement and existing rounding behavior;
- a selection ending inside a source pattern retains only commands after `/` and before `.`;
- empty selections and declaration-only selections produce an empty render;
- source after `.` is neither parsed nor validated;
- existing full-score behavior remains unchanged when no markers are present;
- existing pattern, scale, pitch, timing, range-validation, and output semantics remain intact.

### Integration and regression tests

Add end-to-end coverage for both explicit WAV output and hardware-independent playback dispatch using a fake player. Verify selected WAV metadata, duration, and sample content distinguish selected commands from discarded commands. Confirm atomic destination protection when selected compilation/rendering fails.

Keep the normal suite hardware-independent. Continue to use the existing manual or opt-in playback smoke test for actual device output.

## 5. Implementation sequence

1. Add selection marker items to the boundary-aware score representation and test exact marker recognition and source stopping.
2. Define selection state and marker transition rules in the evaluator, including implicit pattern commits and the no-marker/prefix/suffix cases.
3. Separate pre-selection state preparation from selected pattern collection so discarded audio is never synthesized.
4. Add the intermediate interval representation and compile selected patterns with the necessary state snapshots and source diagnostics.
5. Reset selected logical time and mix placement at `/` (or the beginning for a prefix selection), then render retained patterns using the existing pattern placement model.
6. Integrate the selected render with existing WAV and playback dispatch without changing their user-visible output contracts.
7. Add parser, evaluator, rendering, CLI, and regression tests for all selection and error-boundary cases.
8. Update README and examples to document marker syntax, placement rules, selection timing, and parse-stop behavior.
9. Run formatting, linting, unit tests, integration tests, explicit WAV smoke tests, and the existing playback smoke test where available.

## 6. Completion criteria

The change is complete when:

- Standalone `/` and `.` markers select the specified source interval.
- No markers preserve complete-score behavior; a lone `/` selects the suffix; a lone `.` selects the prefix.
- The most recent `/` before the first subsequent `.` (or end-of-file) controls the selection start, and parsing stops at the terminating `.`.
- Repeated `/` markers discard previously collected audio while preserving accumulated score state.
- Marker lines commit patterns and can be adjacent to pattern content.
- Pre-selection audio is not synthesized, and selected audio starts at time zero.
- Required pre-selection state is preserved, selected state changes work, and existing pattern semantics remain correct.
- Syntax/structural errors before or within the processed interval fail, while content after a terminating `.` is ignored.
- Empty selections produce valid empty renders.
- Playback and explicit WAV output both contain only the selected render.
- Existing atomic output, range validation, scale/pitch/timing behavior, and hardware-independent tests remain intact.
- Formatting, linting, and the complete automated test suite pass.
