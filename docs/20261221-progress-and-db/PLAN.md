# Console Progress Bars and Universal `db` Suffix

## 1. Objective

Add two cohesive features to Linenoise (`lnc`):

1. **Console progress bars (`indicatif`):**
   - Display live, in-place terminal progress bars on `stderr` whenever `stderr` is attached to a TTY (`std::io::stderr().is_terminal()`), across all three execution modes: WAV render (`-o`), direct playback (`lnc <input>`), and watch mode (`-w` / `--watch`).
   - Show a `Rendering` bar with a Unicode block meter and percentage during score rendering, and a `Playing` bar with a Unicode block meter and elapsed/total time during playback:
     ```text
     Rendering [████████████░░░░░░░░░░░░]  50%
     Playing   [████████░░░░░░░░░░░░░░░░] 0:03 (0:14)
     ```
   - Overwrite in place when transitioning from `Rendering` to `Playing`, and clear cleanly on completion, error, reload, or Ctrl-C interruption so terminal output and `lnc:` error diagnostics never collide with a partial bar.
   - Support cooperative Ctrl-C cancellation during rendering and playback in all three modes, exiting cleanly with exit code `0`, clearing any active bar, writing no partial WAV, and printing no spurious `lnc:` error.
   - Produce zero progress output when `stderr` is not a TTY (pipes, redirects, CI, tests).

2. **Case-insensitive `db` suffix & linear-scalar DSP parameters:**
   - Support a universal, case-insensitive `db` suffix (`db`, `dB`, `Db`, `DB`) everywhere numbers are parsed: numeric literals (including signed literals like `-6db`, `+3.5dB`, `-.5db`), sequence items (`&a: [0db -6db -12db]`), scalar expressions (`src/expr.rs`), signal expressions (`src/signal_expr.rs`, both standard and duration modes), and timed expressions (`src/params.rs`), converting via `10^(x / 20)`.
   - Support postfix `(expr)db` on parenthesized expressions across scalar, timed, and audio-rate signal expressions (e.g., `(&a-6)db`, `(~lfo*6)db`, `(-6)db`).
   - Eliminate all dB-parameter exceptions in DSP blocks by migrating `eq`, `compress`, `gate`, `limit`, and `clip` so every amplitude, gain, threshold, ceiling, and ratio parameter in Linenoise is interpreted as a plain linear scalar.
   - Migrate all existing call sites in `examples/*.ln` (including variable defaults), unit/integration tests, and `README.md` to use `db` suffixes so existing examples render equivalently.

---

## 2. Scope Boundaries and Compatibility

- **New crate dependency:** Add `indicatif` (`"0.17"` or latest 0.17/0.18 compatible release; use stable core APIs `ProgressBar`, `ProgressStyle`, `ProgressDrawTarget`) to `[dependencies]` in `Cargo.toml`. No other new crates are required (`std::io::IsTerminal` is in `std`, and `ctrlc` is already a dependency).
- **No new CLI flags:** TTY detection on `stderr` controls progress bar visibility automatically; `cli::USAGE` and `cli::Invocation` do not change.
- **Backward-compatible library entry points:**
  - `linenoise::render(&str) -> Result<Render>`, `app::compile(&Path) -> Result<Render>`, `app::run(&[String], &dyn Player) -> Result<()>`, `watch::run(...) -> Result<()>`, and `watch::run_system(&Path, &dyn Player) -> Result<()>` all retain their existing signatures and behavior.
  - New `*_with_progress` / `*_with_io` entry points carry progress observers and shutdown flags for CLI/watch orchestration and tests.
- **Intentional breaking language change (dB-parameter DSP blocks):**
  - Bare numbers passed to `eq gain`, `compress threshold`/`knee`, `gate threshold`/`range`, `limit ceiling`/`gain`, and `clip ceiling`/`drive` are now interpreted as linear scalars rather than dB. Users write `-6db`, `4db`, `-0.3db`, etc.
  - All in-repo scores (`examples/*.ln`), unit/evaluator/CLI tests, and `README.md` are updated together in this milestone.
- **Header settings note:** `bpm`, `sr`, `ch`, and `bits` are evaluated through `eval_number` / `eval_integer` → `parse_scalar` → `expr::parse_expr` (`src/eval/scope.rs`), so they inherit `db` automatically. Only `root` (`params::parse_root`) and `scale` (`scale::parse_scale`) use dedicated non-expression parsers and do not accept `db`.
- **Out of scope:**
  - Interactive playback controls (pause/seek/scrubbing).
  - A `--no-progress` / `--progress` override flag.
  - Power dB (`10^(x/10)`), dBu/dBV, or `-infdb` literal syntax (note `-1000db` naturally underflows to `0.0`, and `0` is exact linear silence).

---

## 3. Feature 1: Console Progress Bars

### 3.1 Progress Abstraction (`src/progress.rs`)

Create a dedicated `pub mod progress` module (re-exported from `src/lib.rs`) that isolates `indicatif` and terminal detection behind testable traits and RAII guards:

1. **`RenderProgress` trait (`Send + Sync`):**
   ```rust
   pub trait RenderProgress: Send + Sync {
       /// Set the total work units for rendering (called once synthesis is ready to start).
       fn set_total(&self, total: u64);
       /// Advance completed work units by `delta` (called concurrently from worker threads).
       fn inc(&self, delta: u64);
       /// Mark rendering complete (reaches 100% and clears if interactive).
       fn finish(&self);
   }
   ```
   - `NoopRenderProgress`: zero-cost ZST implementation used by `crate::render` and non-TTY/test paths.
   - `BarRenderProgress`: wraps an `indicatif::ProgressBar` plus `total: AtomicU64`, `done: AtomicU64`, `finished: AtomicBool`, and `interactive: bool`:
     - **Hidden until `set_total`:** Constructed with `ProgressBar::hidden()` so parse, compile, or cyclic-bus errors before synthesis never flash a `0%` bar on `stderr`.
     - `set_total(total)`: stores `total` in `self.total` (`Ordering::Release`); if `self.interactive`, attaches `ProgressDrawTarget::stderr_with_hz(20)`, applies the `Rendering` style, sets length to `total.max(1)`, and sets position `0`.
     - `inc(delta)`: updates progress monotonically without race regressions across worker threads:
       ```rust
       let total = self.total.load(Ordering::Acquire);
       let prev = self.done.fetch_add(delta, Ordering::Relaxed);
       let added = prev
           .saturating_add(delta)
           .min(total)
           .saturating_sub(prev.min(total));
       if added > 0 {
           self.pb.inc(added);
       }
       ```
     - `finish()`: atomically sets `finished` (using `swap(true, Ordering::AcqRel)`); if not previously finished, calls `pb.finish_and_clear()`.
     - `Drop`: if `!finished.swap(true, Ordering::AcqRel)`, calls `pb.finish_and_clear()`, guaranteeing no stale progress line is left behind on early `?` error returns or cancellation.

2. **`ProgressUi` and `PlaybackBar` traits (injectable UI factory for `app.rs` and `watch.rs`):**
   ```rust
   pub trait ProgressUi {
       /// Start a rendering progress bar; dropping or finishing clears the line.
       fn start_render(&self) -> Box<dyn RenderProgress>;
       /// Start a playback progress bar for an audio stream of `total_frames` at `sample_rate`.
       fn start_playback(&self, total_frames: usize, sample_rate: u32) -> Box<dyn PlaybackBar>;
   }

   pub trait PlaybackBar {
       /// Update the bar with the latest playback position.
       fn update(&mut self, progress: PlaybackProgress);
       /// Temporarily clear the bar, run `f`, and redraw the bar (used when
       /// reporting non-fatal diagnostics during active playback).
       fn suspend(&mut self, f: &mut dyn FnMut()) {
           f();
       }
       /// Clear the bar from the terminal line (idempotent).
       fn clear(&mut self);
   }
   ```
   - `NoopProgressUi`: returns `NoopRenderProgress` and a no-op `PlaybackBar`. Used by non-TTY runs and existing unit tests.
   - `TerminalProgressUi`:
     - Constructed via `TerminalProgressUi::stderr()`, which caches `std::io::stderr().is_terminal()`.
     - When `false`, returns hidden/no-op bars so zero bytes are ever emitted to non-TTY `stderr`.
     - When `true`, creates `BarRenderProgress` (hidden until `set_total`, then targeting `ProgressDrawTarget::stderr_with_hz(20)`) and `BarPlaybackBar` targeting `ProgressDrawTarget::stderr_with_hz(20)`.

3. **Bar Styles and Formatting:**
   - **Unicode bar characters:** `progress_chars("██░")` (filled `█`, head `█`, unfilled `░`), fixed width of 24 cells inside square brackets `[...]`.
   - **Rendering template:**
     - `"Rendering [{bar:24}] {percent:>3}%"`
     - Example at 50%: `Rendering [████████████░░░░░░░░░░░░]  50%`
     - When `total == 0` (empty/zero-sample score): length is `1`, `finish()` clears cleanly without division by zero.
   - **Playing template:**
     - `"Playing   [{bar:24}] {msg}"` (two trailing spaces after `Playing` align `[` vertically with `Rendering [`).
     - Example at 3s of 14s: `Playing   [█████░░░░░░░░░░░░░░░░░░░] 0:03 (0:14)`
     - Pure helper `pub fn format_playback_time(played_frames: usize, total_frames: usize, sample_rate: u32) -> String`:
       - If `sample_rate == 0`: `"0:00 (0:00)"`.
       - `total_secs = (total_frames as f64 / sample_rate as f64).round() as u64`.
       - `elapsed_secs = (played_frames / sample_rate as usize) as u64`, clamped to `elapsed_secs.min(total_secs)`.
       - If `total_secs < 3600`: format `"{em}:{es:02} ({tm}:{ts:02})"` (e.g., `0:03 (0:14)`, `12:05 (15:30)`).
       - If `total_secs >= 3600`: format `"{eh}:{em:02}:{es:02} ({th}:{tm:02}:{ts:02})"` (e.g., `0:03:12 (1:05:00)`).
     - Bar length is set to `total_frames.max(1) as u64`; `update` sets position to `progress.played_frames.min(progress.total_frames) as u64` and `set_message(format_playback_time(...))`.
     - `BarPlaybackBar::suspend` delegates to `self.pb.suspend(f)`.
     - `BarPlaybackBar`'s `Drop` calls `clear()` (`pb.finish_and_clear()`), ensuring cleanup on any early exit or unwind.

### 3.2 Shared Cancellation Trait (`Shutdown`) and Render Outcome

1. **Thread-safe `Shutdown`:**
   - Require `pub trait Shutdown: Send + Sync` (both existing `SignalShutdown` and test `ManualShutdown` already use `AtomicBool`, which is `Send + Sync`).
   - Add `pub struct NeverShutdown;` implementing `Shutdown` (`false`).
   - Keep `Shutdown` and `SignalShutdown` accessible at `crate::watch::{Shutdown, SignalShutdown}` (re-exporting if moved to a shared module such as `src/progress.rs`) so existing imports remain unbroken.

2. **`RenderOutcome` enum (`src/eval/mod.rs`):**
   ```rust
   #[derive(Debug)]
   pub enum RenderOutcome {
       Completed(Render),
       Cancelled,
   }
   ```
   - `pub fn render_with_progress(source: &str, progress: &dyn RenderProgress, shutdown: &dyn Shutdown) -> Result<RenderOutcome>`
   - `pub fn render(source: &str) -> Result<Render>` calls `render_with_progress(source, &NoopRenderProgress, &NeverShutdown)` and unwraps `RenderOutcome::Completed(r)`.
   - Cooperative cancellation is distinct from `Err(Error)` so Ctrl-C never prints an `lnc:` error and exits cleanly with exit code `0`.

### 3.3 Rendering Progress & Cancellation Instrumentation (`src/eval/`)

1. **Chunked low-overhead reporting & cancellation (`PROGRESS_CHUNK = 4096` samples):**
   - Pass `progress: &dyn RenderProgress` and `shutdown: &dyn Shutdown` into `Evaluator::finish_with_progress`, `render_patterns`, `render_with_buses`, `synthesize_pattern`, `render_command`, `render_command_voices`, `render_bus`, `run_post_bus`, `execute_program`, `execute_program_blocks`, and `execute_post_bus`.
   - Inside `execute_program` and `execute_program_blocks`:
     - Accumulate processed sample count in a local `usize` counter; every `PROGRESS_CHUNK` (4096) samples:
       - Check `if shutdown.is_shutdown()` and abort early (returning a lightweight internal `Ok(false)` / cancelled flag).
       - Call `progress.inc(accum as u64)` and reset to `0`.
     - On normal completion of the voice, flush any remainder `accum`.
   - Inside `run_post_bus` and `execute_post_bus`:
     - Accept an explicit `progress_budget: u64` parameter (`meta.active_end as u64` for command post-bus; `bus_budget` for `render_bus`).
     - Maintain `reported: u64 = 0`. Every `PROGRESS_CHUNK` samples:
       - Check `if shutdown.is_shutdown()` and abort early (without crediting remaining budget).
       - Compute target progress within the active span: when `active_end > 0`, `target = ((sample.min(active_end) as u128 * progress_budget as u128) / active_end as u128) as u64`; if `target > reported`, call `progress.inc(target - reported)` and set `reported = target`.
     - On normal return (not cancelled, not error), credit any remaining `progress_budget.saturating_sub(reported)` so every post-bus/bus node accounts for its exact budget and never overflows `total_work` even when upstream reverb/delay tails push a `@bus`'s `active_end` past `score_samples`.
   - Also check `shutdown.is_shutdown()` before starting each pattern/command/wave and before `finalize_mix`. When cancelled, return `Ok(RenderOutcome::Cancelled)` without calling `progress.finish()` (the caller drops `render_bar`, whose `Drop` clears the line).
   - Because `PROGRESS_CHUNK = 4096` only touches atomics ~11 times per second of audio per voice, DSP hot-loop overhead is negligible (<0.1%).

2. **Total work calculation (monotonic & exact 100%):**
   - **Fast path (`render_patterns`):**
     - Pre-compute `total_work: u64` before spawning pattern threads:
       - For each pattern with a valid start:
         - For each command `index`:
           - Output buffer len for voices is `meta.active_end` if `meta.bus`, else `pattern.rendered_len`.
           - Voice work = sum over voices of command `index` of `(voice.end.min(buf_len).saturating_sub(voice.start)) as u64 * unison_count as u64`.
           - Post-bus work = `meta.active_end as u64` if `meta.bus`, else `0`.
     - Call `progress.set_total(total_work)`.
     - All pattern threads call `progress.inc(...)` concurrently (`RenderProgress: Sync`).
     - After `finalize_mix` succeeds, call `progress.finish()` and return `Ok(RenderOutcome::Completed(render))`.
   - **Bus graph path (`render_with_buses`):**
     - Complete bus graph construction, Kahn's topological sort, and cyclic-bus validation **first** so cyclic routing errors return before `progress.set_total` is ever called (no bar flash on error).
     - Pre-compute `total_work: u64` before executing topological waves:
       - Command work: for every command node `(p, c)`, compute voice work (`(voice.end.min(buf_len).saturating_sub(voice.start)) as u64 * unison_count as u64`, where `buf_len = meta.active_end` if `template.has_bus` else `meta.max_end`) plus command post-bus work (`meta.active_end as u64` if `template.has_bus` else `0`).
       - Defined `@bus` work: compute `bus_budget = score_samples.max(1) as u64` (where `score_samples` is the max `starts[p] + pattern.rendered_len` across patterns), and add `bus_budget` for each defined bus node (`bus_def[b].is_some()`).
     - Call `progress.set_total(total_work)`.
     - When `render_bus` runs for a defined bus:
       - If `active_end == 0`: immediately `progress.inc(bus_budget)`.
       - Otherwise: pass `bus_budget` as `progress_budget` to `run_post_bus` / `execute_post_bus` so reported progress scales smoothly across `0..=bus_budget` and credits any remainder on normal return, never overflowing `total_work`.
     - After `finalize_mix` succeeds, call `progress.finish()` and return `Ok(RenderOutcome::Completed(render))`.
   - On any synthesis error (`Err`), returning early drops the `Box<dyn RenderProgress>` guard in the caller without calling `finish()`, clearing the bar cleanly before the error is printed.

### 3.4 Playback Progress Instrumentation (`src/playback.rs`)

1. **Progress value type:**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub struct PlaybackProgress {
       pub played_frames: usize,
       pub total_frames: usize,
       pub sample_rate: u32,
   }
   ```
2. **`PlaybackSession` trait extension:**
   - Add `fn progress(&self) -> PlaybackProgress;` to `PlaybackSession`.
   - Implement on `CpalSession`:
     - Store `sample_rate: u32` and `total_frames: usize` on `CpalSession`.
     - Lock `self.shared` briefly to read `state.position` and `state.channels`, returning `PlaybackProgress { played_frames: (state.position / state.channels.max(1)).min(self.total_frames), total_frames: self.total_frames, sample_rate: self.sample_rate }`.
   - Update existing test `PlaybackSession` doubles (`DoneSession`, `CountingSession`, watch test sessions) to implement `progress()`.

### 3.5 Mode Lifecycle, Overwrite-in-Place, and Ctrl-C Handling (`src/app.rs`, `src/watch.rs`, `src/main.rs`)

1. **Entry points & backward compatibility:**
   - `src/main.rs`: installs `SignalShutdown::install()?` once at CLI startup and calls `app::run_with_io(&arguments, &CpalPlayer, &TerminalProgressUi::stderr(), &shutdown)`.
   - `app::run(arguments, player)` remains backward-compatible:
     - For `-w` / `--watch`: calls `watch::run_system(&input, player)` (preserving existing watch behavior).
     - For `-o` and direct playback: calls `app::run_with_io(arguments, player, &NoopProgressUi, &NeverShutdown)` (so unit tests calling `app::run` never install global `ctrlc` handlers or emit terminal output).
   - `app::compile(input)` remains unchanged (delegates to `compile_with_progress(input, &NoopRenderProgress, &NeverShutdown)`).
   - `app::compile_with_progress(input, progress, shutdown) -> Result<RenderOutcome>` maps source diagnostics onto `input.display()` just like `compile`.
   - `watch::run_system(input, player)` remains intact (installs `SignalShutdown::install()?` and calls `watch::run_system_with_io(input, player, &TerminalProgressUi::stderr(), &shutdown)`).
   - `watch::run_system_with_io(input, player, progress_ui, shutdown)` creates `NotifyWatcher::new(input)?` and calls `watch::run_with_progress(input, player, &watcher, shutdown, &StderrReporter, progress_ui, &WatchOptions::default())`.
   - `watch::run(input, player, events, shutdown, reporter, options)` remains intact and delegates to `watch::run_with_progress(..., &NoopProgressUi, options)`.

2. **WAV render mode (`lnc -o OUTPUTFILE <input>`):**
   - Create `render_bar = progress_ui.start_render()`.
   - Run `let outcome = compile_with_progress(&input, &*render_bar, shutdown)?;`.
   - Drop `render_bar` (already cleared if `Completed` called `finish()`, or cleared by `Drop` if `Cancelled` or `Err`).
   - Match `outcome`:
     - `RenderOutcome::Cancelled` => return `Ok(())` (no WAV written, exit code `0`).
     - `RenderOutcome::Completed(render)`:
       - Check `if shutdown.is_shutdown() { return Ok(()); }` before touching the output file.
       - Write WAV via `wav::write(&output, &render)`.

3. **Direct playback mode (`lnc <input>`):**
   - Create `render_bar = progress_ui.start_render()`.
   - Run `let outcome = compile_with_progress(&input, &*render_bar, shutdown)?;`.
   - Drop `render_bar` (clears `Rendering` line in place).
   - Extract `render` from `RenderOutcome::Completed(render)` (on `Cancelled` or `shutdown.is_shutdown()`, return `Ok(())`).
   - Record `total_frames = render.samples.len() / render.channels.max(1) as usize` and `sample_rate = render.sample_rate`.
   - Start playback via `let mut session = player.start(render)?;`.
   - Create `let mut play_bar = progress_ui.start_playback(total_frames, sample_rate);` (draws `Playing [...] 0:00 (M:SS)` on the same terminal line).
   - Poll loop (`POLL = Duration::from_millis(50)`):
     - If `shutdown.is_shutdown()`: call `session.cancel()`, `play_bar.clear()`, and return `Ok(())` (exit code `0`).
     - Update `play_bar.update(session.progress())`.
     - Match `session.wait(POLL)`:
       - `Ok(true)` => `play_bar.clear(); return Ok(());`
       - `Ok(false)` => continue loop
       - `Err(e)` => `play_bar.clear(); return Err(e);`

4. **Watch mode (`lnc -w <input>`):**
   - State holds `play_bar: Option<Box<dyn PlaybackBar>>` alongside `session: Option<Box<dyn PlaybackSession>>`.
   - **Startup:** No bar shown (idle until first file change).
   - **On `WatchMessage::Change`:** Stop `session` and `clear()`/`take()` `play_bar` immediately before starting debounce.
   - **On debounce due (`attempt`):**
     - Ensure any previous `play_bar` is cleared/taken.
     - Create `render_bar = progress_ui.start_render()`.
     - Run `let result = app::compile_with_progress(input, &*render_bar, shutdown);`.
     - Drop `render_bar` **before** reporting any error or starting playback:
       - On `Ok(RenderOutcome::Completed(render))`: `render_bar` was already finished/cleared by `render_with_progress`. Start `player.start(render)`:
         - On `Ok(active)`: store `session = Some(active)` and `play_bar = Some(progress_ui.start_playback(total_frames, sample_rate))`.
         - On `Err(error)`: call `reporter.report(&error)`.
       - On `Ok(RenderOutcome::Cancelled)`: `drop(render_bar)` clears the line without calling `finish()`, leaves `session = None`, and the main loop's `shutdown.is_shutdown()` exits cleanly with `Ok(())`.
       - On `Err(error)`: `drop(render_bar)` clears the line via `Drop` without calling `finish()`, then calls `reporter.report(&error)`.
   - **On each watch loop iteration:**
     - If `session` is active: update `play_bar` with `active.progress()`.
     - In `reap`: if `active.wait(Duration::ZERO)` returns `Ok(true)` or `Err(error)`, clear and drop `play_bar` **before** calling `reporter.report(&error)` so error messages never interleave with the bar.
   - **On `WatchMessage::Error`:** If `play_bar` is active, call `bar.suspend(&mut || reporter.report(&Error::new(message.clone())))` so the diagnostic prints cleanly without corrupting the bar; otherwise call `reporter.report` directly.
   - **On `shutdown.is_shutdown()` or `WatchMessage::Closed`:** Stop `session`, clear and drop `play_bar`, then return.

---

## 4. Feature 2: Universal Case-Insensitive `db` Suffix

### 4.1 Shared `db` Unit Scanner and Conversion (`src/params.rs`)

Add two `pub(crate)` helpers in `src/params.rs` (alongside `scan_duration_unit` and `to_seconds`):

1. **`scan_db_unit(bytes: &[u8], pos: usize) -> Option<usize>`:**
   - Checks that `pos + 2 <= bytes.len()`, `bytes[pos].eq_ignore_ascii_case(&b'd')`, and `bytes[pos + 1].eq_ignore_ascii_case(&b'b')`.
   - Checks boundary: the byte at `pos + 2` (if any) must **not** satisfy `c.is_ascii_alphanumeric() || c == b'_' || c == b'.'`.
   - Returns `Some(2)` on match, `None` otherwise.
   - Examples:
     - `6db`, `-6dB`, `+3.5DB`, `0Db`, `(-6)db+1`, `6db*2` → `Some(2)`
     - `6d`, `6dba`, `6db2`, `6db_x`, `6db.5` → `None`

2. **`db_to_linear(db: f64, line: usize) -> Result<f64>`:**
   - First check `if !db.is_finite()` → `Err(Error::at(line, "dB value must be finite"))` (prevents `-inf` or `NaN` from silently folding to `0.0`).
   - Compute `let lin = 10f64.powf(db / 20.0);`.
   - Check `if !lin.is_finite()` → `Err(Error::at(line, "dB value overflows finite range"))`.
   - Return `Ok(lin)`.
   - Exact properties:
     - `0db` → `1.0` (exact)
     - `20db` → `10.0` (exact)
     - `-20db` → `0.1`
     - `-6db` → `10^(-6/20) ≈ 0.5011872336272722`
     - `+6db` → `10^(6/20) ≈ 1.9952623149688795`
     - `-10000db` → `0.0` (finite underflow to exact silence)
   - Unify `src/dsp/mod.rs::db_to_lin` to `10f64.powf(db / 20.0)` so parser conversions and DSP defaults/clamps agree to the last bit.

### 4.2 Grammar, Sign Precedence, and Postfix `(expr)db`

Across **all** expression parsers (`src/expr.rs`, `src/signal_expr.rs`, `src/params.rs::TimedParser`), the exact rules are:

1. **Signed numeric `db` literals (`parse_unary`, `parse_slide_target`, and `parse_chord_element`):**
   - When `parse_unary` or `parse_slide_target` encounters `+` or `-`, check whether the byte **immediately** following the sign (no intervening whitespace) starts an unsigned decimal literal (`c.is_ascii_digit() || c == b'.'`) whose end is immediately followed by `scan_db_unit`:
     - If matched, consume the sign, digits/decimal, and `db` suffix as a single signed dB literal, returning `Num(db_to_linear(sign * value, line)?)`.
     - **Overflow is a hard error:** Once the signed decimal + `db` suffix matches syntactically, any error from `db_to_linear` (e.g., `+10000db` or overflowed decimal `-1e...` / huge digit string) is returned immediately as `Err` rather than backtracking to unary `+`/`-`.
     - If no valid decimal + `db` suffix follows (e.g., `-6`, `-(6db)`, `- 6db`, `-&a`), restore `self.pos` to the sign and fall through to standard unary `+`/`-` handling.
   - Resulting precedence:
     - `-6db` → `Num(10^(-6/20))` (`≈ +0.5012`)
     - `+6db` → `Num(10^(6/20))` (`≈ +1.9953`)
     - `-0db` → `Num(1.0)`
     - `-.5db` → `Num(10^(-0.5/20))`
     - `-(6db)` → `Neg(Num(10^(6/20)))` (`≈ -1.9953`)
     - `-(-6db)` → `Neg(Num(10^(-6/20)))` (`≈ -0.5012`)
     - `--6db` → `Neg(Num(10^(-6/20)))` (`≈ -0.5012`) (outer unary `-` negates inner signed literal `-6db`)
     - `1-6db` → `Sub(Num(1.0), Num(10^(6/20)))` (`≈ -0.9953`) (binary `-` subtracts `6db` from `1`)
     - `1+-6db` → `Add(Num(1.0), Num(10^(-6/20)))` (`≈ 1.5012`)
     - `2*-6db` → `Mul(Num(2.0), Num(10^(-6/20)))` (`≈ 1.0024`)
     - `~glide<-6db` → slide target is `Num(10^(-6/20))` (`≈ +0.5012`)
   - In `parse_chord_element` (`src/signal_expr.rs`):
     - Enforce the same no-whitespace-after-sign rule for signed dB literals: record whether a sign was consumed and whether whitespace appeared between the sign and the number. When no whitespace separated the sign from a numeric literal followed immediately by `scan_db_unit`, consume the suffix and return `vec![db_to_linear(sign * value, line)?]` (returning overflow errors directly). If whitespace separated the sign from `6db` (e.g., `- 6db` in direct API calls), apply `sign * db_to_linear(value, line)?` consistent with `parse_unary`. (Note literals like `Db4` start with `D`, never a digit, so there is zero conflict.)

2. **Unsigned numeric `db` literals (`parse_number` / `parse_duration_atom`):**
   - After scanning an unsigned decimal literal `value`:
     - In `expr.rs` and `signal_expr.rs` (normal mode): if `scan_db_unit` matches, consume 2 bytes and return `Num(db_to_linear(value, line)?)`.
     - In `params.rs::TimedParser` and `signal_expr.rs` (duration mode):
       - Check `scan_duration_unit` first (`ms`/`s`/`b`).
       - Next check `scan_db_unit` (`db` case-insensitive): consume 2 bytes and return unitless `Num(db_to_linear(value, line)?)` (`is_dur: false`).
       - Otherwise if the next byte is ASCII alphabetic, keep the existing error `"invalid duration unit after number"` (preserving existing test expectations such as `duration_signal_errors_report_a_line`).
       - Check `N/D<unit>` fraction shorthand only when no suffix matched; `1/6db` is ordinary division `1 / (6db)`, while `1/4b` remains a duration literal.

3. **Postfix `(expr)db` (`parse_primary` after `)`):**
   - Immediately after consuming `)` (no intervening whitespace, matching `(expr)b`):
     - In `expr.rs`: if `scan_db_unit` matches, consume 2 bytes and wrap in `Expr::Db(Box::new(inner))`.
     - In `signal_expr.rs`:
       - In normal mode (`duration_bpm.is_none()`): if `scan_db_unit` matches, consume 2 bytes and wrap in `RawSignalExpr::Db(Box::new(inner.expr))`.
       - In duration mode (`duration_bpm.is_some()`): check `scan_duration_unit` first, then `scan_db_unit`:
         - If `scan_db_unit` matches: if `inner.is_dur` is `true`, return `Err(Error::at(line, "invalid duration arithmetic: cannot apply 'db' to a duration"))`; else consume 2 bytes and return `ParsedExpr { expr: RawSignalExpr::Db(Box::new(inner.expr)), is_dur: false }`.
         - If any other ASCII alphabetic byte follows `)`, keep the existing error `"invalid duration unit after ')'"`.
     - In `params.rs::TimedParser`:
       - Check `scan_duration_unit` first (`TimedExpr::ApplyUnit`), then `scan_db_unit` (`TimedExpr::Db(Box::new(inner))`), then keep `"invalid duration unit after ')'"` for any other ASCII alphabetic byte.

### 4.3 AST & Evaluator Extensions

1. **`src/expr.rs`:**
   - Add `Expr::Db(Box<Expr>)`.
   - Update `collect_slots`, `chord_len`, `chord_count` to recurse into `Db(e)`.
   - Update `eval`: `Expr::Db(e)` evaluates `e`; `None` propagates rest, `Some(v)` returns `db_to_linear(v, line).map(Some)`.
   - Update `eval_voices`: `Expr::Db(e)` evaluates `e`; `None` propagates rest, `Some(values)` maps `db_to_linear(v, line)` across every lane.

2. **`src/params.rs`:**
   - Add `TimedExpr::Db(Box<TimedExpr>)` and recurse in `TimedExpr::collect_slots`.
   - Update `eval_timed`:
     - `TimedExpr::Db(e)`:
       - `Ok(Some(TimedValue::Num(v)))` → `db_to_linear(v, line).map(|lin| Some(TimedValue::Num(lin)))`
       - `Ok(Some(TimedValue::Dur(..)))` → `Err(Error::at(line, "invalid duration arithmetic: cannot apply 'db' to a duration"))`
       - `Ok(None)` → `Ok(None)` (rest propagation)
   - Update `strict_number(token: &str) -> Option<f64>` (used by sequence parsing `parse_slot_token` and `parse_pitch_element`):
     - After parsing the strict signed decimal digits, check whether `val.is_finite()`; if `scan_db_unit` matches at the end of `token` (consuming all remaining bytes), return `Some(10f64.powf(val / 20.0)).filter(|v| v.is_finite())`; if no suffix remains at end of `token`, return `Some(val)`.
     - This automatically enables `db` literals in `&amp: [0db -6db -12db]`, `&g: [-3db 0db +3db]`, numeric sequences, duration multipliers, and chord/pitch elements, while rejecting overflow (e.g., `10000db` or a decimal overflowing `f64` to `-inf`/`+inf`).
     - Verify `SeqKind::Amp` accepts `-6db` (linear `0.501 >= 0.0`) and still rejects negative linear values like `-0.5`.

3. **`src/signal_expr.rs`:**
   - Add `RawSignalExpr::Db(Box<RawSignalExpr>)`.
   - Update `RawSignalExpr::collect_slots` and `to_scalar_expr` (maps `RawSignalExpr::Db(e)` → `Expr::Db(Box::new(to_scalar_expr(e, line)?))`).

4. **`src/eval/signal.rs`, `src/eval/evaluator.rs`, `src/eval/compile.rs`, and `src/eval/command.rs`:**
   - Add `ResolvedSignal::Db(Box<ResolvedSignal>)`.
   - Update `resolve_signal_expr` in `src/eval/evaluator.rs` to map `RawSignalExpr::Db(e)` → `ResolvedSignal::Db(...)`.
   - Update all exhaustive and **wildcard-matched** `ResolvedSignal` visitors:
     - `ResolvedSignal::collect_slots`, `is_pure` (`e.is_pure()`), `collect_env_duration`, `eval_scalar` (calls `db_to_linear`), and `validate_scalars_at` (for impure `Db(e)`, recurse into `e`; for pure `Db(e)`, `eval_scalar` validates finiteness at compile time).
     - `src/eval/signal.rs`: `uses_post_forbidden` — explicitly match `ResolvedSignal::Db(e) => uses_post_forbidden(e)` (so `(&slot)db`, `(~env)db`, `($amp)db`, and pre-bus taps inside `(...)db` are still rejected after `bus` and in `@bus:`).
     - `src/eval/signal.rs`: `collect_env_duration_with_taps` — explicitly match `ResolvedSignal::Db(e)` and recurse (so envelopes inside `gain level=(~env*12-12)db` extend voice release tails properly).
     - `src/eval/signal.rs`: `build_post_bus_track` — explicitly match `ResolvedSignal::Db(e) => SignalTrack::fold_db(build_post_bus_track(e))`.
     - `src/eval/compile.rs`: `BlockCompiler::check_taps` — explicitly match `ResolvedSignal::Db(e)` and recurse (so invalid/pre-bus taps inside `($tap)db` are rejected).
     - `src/eval/compile.rs`: `fold_const_inner` — explicitly match `ResolvedSignal::Db(e)`, folding `Some(v)` to `Some(lin)` when `v.is_finite() && lin.is_finite()` (so compile-time constant parameters like `delay max` / `comb` buffer sizing fold constant `(expr)db` expressions).
     - `src/eval/command.rs`: `literal_chord_count` and `literal_chord_len` — explicitly match `ResolvedSignal::Db(e)` and recurse.
     - `src/eval/command.rs`: `CommandRecipe::build_track` — handle `ResolvedSignal::Db(e)` by mapping through `SignalTrack::fold_db`.
   - Add `SignalTrack::Db(Box<SignalTrack>)` and infallible `SignalTrack::fold_db(inner: SignalTrack) -> SignalTrack`:
     - When `inner` is `SignalTrack::Const(v)` and `v.is_finite()`, compute `let lin = 10f64.powf(v / 20.0);` and return `SignalTrack::Const(lin)` if `lin.is_finite()`, else keep `SignalTrack::Db(Box::new(SignalTrack::Const(v)))` so runtime `eval` reports the overflow error with `line` (matching `fold_div`).
     - In `SignalTrack::eval`: evaluate inner to `v` and return `db_to_linear(v, line)` (catches runtime overflow of audio-rate signals like `(~env*10000)db`).
     - In `SignalTrack::compile_fast` (`src/eval/signal.rs`): match `SignalTrack::Db(e)`: if `e.compile_fast(const_pitch, const_amp)` yields `FastMod::Const(v)` with `v.is_finite()` and finite `lin = 10f64.powf(v / 20.0)`, fold to `FastMod::Const(lin)`; otherwise return `FastMod::Dynamic` (matching `SignalTrack::Degree`).

---

## 5. DSP Block Migration to Plain Linear Scalars

Every DSP parameter that currently interprets raw numbers as dB is converted to a plain linear scalar. All five blocks are listed below with exact defaults, clamps, and internal math:

| Block | File | Parameter | Old (dB) default & clamp | New (linear) default & clamp | Internal math & safety guarantees |
|---|---|---|---|---|---|
| `eq` | `src/dsp/eq.rs` | `gain` | `0.0`, `[-24, 24]` | `1.0` (`0db`), `[db_to_lin(-24.0), db_to_lin(24.0)]` | Clamp `gain` to `[EQ_GAIN_MIN, EQ_GAIN_MAX]` **inside `Eq::process`** (as well as `EqProcessor::process`) so direct Rust callers cannot pass `<= 0.0` or `NaN` into `sqrt()`. Compute `let a = gain.sqrt();` (exact: `sqrt(10^(dB/20)) == 10^(dB/40)`). Cache key `last_gain` tracks clamped linear gain. |
| `compress` | `src/dsp/compress.rs` | `threshold` | `-12.0`, `<= 0` | `db_to_lin(-12.0)`, `[0.0, 1.0]` | Clamp `threshold` to `[0.0, 1.0]` inside `Compress::process`; compute `threshold_db = lin_to_db(threshold)` (note `lin_to_db` floors at `1e-12` = `-240 dB`, so `threshold=0` compresses safely without NaN/inf). |
| `compress` | `src/dsp/compress.rs` | `knee` | `0.0`, `[0, 24]` | `1.0` (`0db`), `[1.0, db_to_lin(24.0)]` | Clamp `knee` to `[1.0, db_to_lin(24.0)]` inside `Compress::process`; `knee_db = lin_to_db(knee).max(0.0)`. At `knee <= 1.0` (including `knee=0` or `knee=0db`), `knee_db == 0.0` (hard knee). At `knee=6db`, `knee_db == 6.0`. |
| `gate` | `src/dsp/gate.rs` | `threshold` | `-30.0`, `<= 0` | `db_to_lin(-30.0)`, `[0.0, 1.0]` | Clamp `threshold` to `[0.0, 1.0]` **inside `Gate::process`**; compare `peak >= threshold` directly in linear domain (at `threshold=0`, gate is always open). When `peak < threshold` and hold expired, `under = lin_to_db(threshold) - lin_to_db(peak)`. |
| `gate` | `src/dsp/gate.rs` | `range` | `-60.0`, `[-120, 0]` | `db_to_lin(-60.0)`, `[0.0, 1.0]` | Clamp `range` to `[0.0, 1.0]` **inside `Gate::process`** (preventing `f64::clamp(range, 1.0)` from panicking if a direct caller passes `range > 1.0`). Compute `target = db_to_lin(-(ratio - 1.0) * under).clamp(range, 1.0)`. Allows `range=0` for full silence and matches old behavior identically across `[-120db, 0db]`. |
| `limit` | `src/dsp/limit.rs` | `ceiling` | `-0.1`, `[-60, 0]` | `db_to_lin(-0.1)`, `[db_to_lin(-60.0), 1.0]` | `ceil_lin = ceiling.clamp(CEIL_MIN, 1.0)` directly inside `Limit::process` (no per-sample `db_to_lin`). |
| `limit` | `src/dsp/limit.rs` | `gain` | `0.0`, `[-24, 36]` | `1.0` (`0db`), `[db_to_lin(-24.0), db_to_lin(36.0)]` | `gain_lin = gain.clamp(GAIN_MIN, GAIN_MAX)` directly inside `Limit::process` (no per-sample `db_to_lin`). |
| `clip` | `src/dsp/clip.rs` | `ceiling` | `0.0`, `[-24, 0]` | `1.0` (`0db`), `[db_to_lin(-24.0), 1.0]` | `ceil = ceiling.clamp(CEIL_MIN, 1.0)` directly inside `Clip::process` (no per-sample `db_to_lin`). |
| `clip` | `src/dsp/clip.rs` | `drive` | `0.0`, `[-12, 24]` | `1.0` (`0db`), `[db_to_lin(-12.0), db_to_lin(24.0)]` | `gain = drive.clamp(DRIVE_MIN, DRIVE_MAX)` directly inside `Clip::process` (no per-sample `db_to_lin`). |

**Unchanged DSP blocks (already linear/dimensionless):**
- `gain level`, `compress level`, `clip knee`, `send level`, `distort drive`/`level`, `fold drive`, `transient attack`/`sustain` (`[-1, 1]` scaling ±12 dB internally), `osc`/`filter`/`reverb`/`delay`/`chorus`/etc.

**Call-site & documentation migration:**
1. **DSP unit tests:** Update direct Rust calls (`Eq::process`, `Compress::process`, `Gate::process`, `Limit::process`, `Clip::process`) to pass linear values (using `db_to_lin(...)` or plain scalars like `1.0`), and add tests verifying `knee=0` and `knee=1.0` both yield hard knee, `gate range=0.0` silences fully, `Gate::process` with `range > 1.0` does not panic, and `Eq::process` with `gain <= 0.0` clamps safely without `NaN`.
2. **Score/evaluator/integration tests (`src/eval/tests.rs`, `tests/`):** Audit every `eq`, `compress`, `gate`, `limit`, `clip` occurrence in `.ln` test strings and add `db` suffixes where dB values were intended (e.g., `eq freq=800 gain=-3db`, `compress knee=6db`).
3. **All examples (`examples/*.ln` and code snippets in `examples/*.md`):** Perform an exhaustive audit of **every** `.ln` file in `examples/` — including direct parameter arguments **and** variable defaults such as `examples/synth1.ln:40` (`gain=${eq.gain=0}` → `gain=${eq.gain=0db}`) — across all affected examples (`black_baby.ln`, `blade_runner.ln`, `blocks.ln`, `bossa_nova.ln`, `bug_powder_dust.ln`, `celtic_flute.ln`, `church_organ.ln`, `cosmic_gong.ln`, `dark_and_long.ln`, `deep_note.ln`, `dynamics.ln`, `fallout.ln`, `funk_bass.ln`, `goa_trance.ln`, `liquid_dnb.ln`, `midnight_jazz.ln`, `modular.ln`, `omen_trance.ln`, `rendezvous.ln`, `space.ln`, `spiral_tribe.ln`, `synth1.ln`, `tapu.ln`, `the_orange_theme.ln`, `tresor_acid.ln`, plus any others discovered by grepping).
4. **Documentation (`README.md`):**
   - Document the `db`/`dB` numeric and `(expr)db` suffix (formula, case-insensitivity, sign precedence `-6db` vs `-(6db)` vs `1-6db`, audio-rate `(expr)db`, sequence usage).
   - Update the parameter tables and examples for `eq`, `compress`, `gate`, `limit`, and `clip` to state linear defaults/ranges with `db` equivalents.
   - Briefly mention console progress bars in the CLI usage section.

---

## 6. Acceptance Criteria & Verification

### Progress Bars & Ctrl-C Cancellation
1. **TTY gating:** Running `lnc` with `stderr` redirected/piped (non-TTY) produces zero ANSI/progress bytes on `stdout` or `stderr` in `-o`, playback, and `-w` modes.
2. **Formatting unit tests (`src/progress.rs`):**
   - `format_playback_time` formats `<1h` as `M:SS (M:SS)` (`0:03 (0:14)`, `12:05 (15:30)`), `>=1h` as `H:MM:SS (H:MM:SS)` (`0:03:12 (1:05:00)`), clamps `elapsed <= total`, and handles `sample_rate == 0` / `total_frames == 0` without panicking.
   - `BarRenderProgress` starts hidden until `set_total` is called, and concurrent `inc` calls from multiple threads never regress position or exceed `total`.
3. **Render progress & cancellation unit tests (`src/eval/tests.rs`):**
   - With a recording `RenderProgress` spy on fast-path (`render_patterns`, single- and multi-pattern), bus-graph (`render_with_buses`, including a `@bus` whose reverb/delay tail pushes `active_end > score_samples`), and empty/silent scores:
     - `set_total` is called once before increments (and **not** called on parse, compile, or cyclic-bus errors).
     - Reported progress is monotonically non-decreasing, never exceeds `total`, reaches `total`, and `finish()` is called on success.
     - On a render error, `finish()` is not called and the guard drops cleanly.
     - When `Shutdown` becomes `true` mid-render, `render_with_progress` aborts promptly and returns `Ok(RenderOutcome::Cancelled)` without calling `finish()`.
4. **Playback & orchestration tests (`src/playback.rs`, `src/app.rs`, `src/watch.rs`):**
   - `PlaybackSession::progress()` advances monotonically from `0` to `total_frames` and never exceeds `total_frames`.
   - Using injectable recording `ProgressUi` and `Shutdown` doubles:
     - WAV mode (`-o`): `start_render` → `finish`/drop before WAV write; `start_playback` is never called; when cancelled during render or before write, returns `Ok(())`, clears the bar, and writes no output file.
     - Direct playback: `start_render` → `finish`/drop → `start_playback` → `update` → `clear` on completion; when `Shutdown` triggers during render or playback, cancels/clears cleanly and returns `Ok(())`.
     - Watch mode (`-w`): idle startup creates no bars; on change, active playback bar is cleared before debounce; on debounce, `Rendering` bar finishes/clears before `Playing` bar start, or drops (without `finish()`) before error reporting; on playback error or completion, `Playing` bar clears before error reporting; on `WatchMessage::Error` during playback, `suspend` wraps the report; on shutdown (including mid-render), bars are cleared and `run_with_progress` returns `Ok(())`.

### `db` Suffix & DSP Linear Migration
5. **Parser, compiler & evaluator unit tests (`src/expr.rs`, `src/signal_expr.rs`, `src/params.rs`, `src/eval/tests.rs`):**
   - Case-insensitive literals: `0db == 1.0`, `0dB == 1.0`, `0DB == 1.0`, `0Db == 1.0`, `20db == 10.0`, `-20db ≈ 0.1`, `-6db ≈ 0.501187`, `+6db ≈ 1.995262`, `-.5db`.
   - Sign precedence: `-6db > 0`, `-(6db) < 0`, `-(-6db) < 0`, `--6db < 0`, `1-6db ≈ 1.0 - 1.995262`, `1+-6db ≈ 1.501187`, `2*-6db ≈ 1.002374`, chord elements `-6db,0db` vs `- 6db,0db`.
   - Postfix `(expr)db`: `(-6)db == -6db`, `(&a-6)db` per step (with rest propagation), `(~lfo*6)db` at audio rate, `~glide<-6db` and `~glide<(-6)db` slide targets, `(-6)db*1s` in duration expressions, post-bus `(~lfo*6)db`, and compile-time constant folding of `(-6)db` inside `delay max`/`comb`.
   - Validation through `Db(...)`: post-bus forbidden refs (`(&slot)db`, `(~env)db`, `($amp)db`, pre-bus `($tap)db` after `bus`) are still rejected; envelopes inside `gain level=(~env*12-12)db` extend voice release tails; chord literals inside `(...)db` are counted/handled properly.
   - Sequences: `&a: [0db -6db -12db]` in `amp` and numeric sequences; `Db4` / `dB3` note literals remain unaffected.
   - Error cases: overflow (`10000db`, `+10000db`, `(10000)db`, audio-rate overflow), non-finite input (`(-inf)db`), invalid trailing identifiers (`6dba`, `6db2`, `6d`), applying `db` to a duration (`(1b)db`, `(10ms)db`), and preserving `"invalid duration unit"` errors in duration mode.
6. **DSP linear-scalar tests (`src/dsp/*.rs`, `src/eval/tests.rs`):**
   - `eq`, `compress`, `gate`, `limit`, `clip` produce identical audio for linear inputs and `db`-suffixed score inputs (e.g., `eq gain=2` ≈ `eq gain=6.0206db`, `compress knee=0` == `compress knee=1` == `compress knee=0db`, `gate range=0` silences fully).
   - Direct Rust calls `Gate::process(..., range > 1.0)` and `Eq::process(..., gain <= 0.0)` clamp safely without panicking or producing `NaN`.
7. **Golden equivalence of migrated examples:**
   - Before migrating the 5 DSP blocks and `examples/*.ln`, capture reference renders (samples or hashes) for **every** `examples/*.ln` file that uses `eq`, `compress`, `gate`, `limit`, or `clip` (including `synth1.ln` and all 25+ affected examples); after migration, every example compiles cleanly and renders identically within floating-point tolerance (`<= 1e-12` max sample difference).
8. **Full suite:** `cargo test` passes with zero warnings (`cargo clippy` clean if run).
