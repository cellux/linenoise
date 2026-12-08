# Audio playback CLI implementation plan

## 1. Objective

Change the existing `ln` command-line behavior so that WAV output is opt-in and successful renders are otherwise played through the default audio device.

The existing score language, compiler, renderer, input-path resolution, validation rules, and synthesis behavior remain unchanged unless required to support the new output paths.

## 2. User-visible behavior

### CLI forms

Support one positional input path and an optional `-o OUTPUTFILE` option, with the option accepted before or after the input path:

```text
ln input.ln
ln input.ln -o output.wav
ln -o output.wav input.ln
```

Reject missing or repeated options, missing option values, extra positional arguments, and unknown options with a usage diagnostic and nonzero exit status. Preserve the existing exact-input lookup and extensionless `.ln` fallback.

### Explicit WAV output

When `-o OUTPUTFILE` is supplied:

- Compile and render the complete score before touching the destination.
- Use `OUTPUTFILE` exactly as supplied; do not derive or append an extension.
- Preserve the existing 16-bit PCM WAV encoding, configured sample rate, configured channel count, stereo duplication, range validation, and atomic temporary-file replacement behavior.
- Replace an existing destination only after successful compilation, complete rendering, validation, and successful temporary WAV finalization.
- Do not play the result.

### Default playback

When `-o` is omitted:

- Compile and render the complete score before opening the audio stream.
- Select the system default output device through CPAL.
- Require an output configuration whose channel count and sample rate exactly match the rendered score’s configured `ch` and `sr`.
- Search the device’s supported output configurations if its default configuration does not match. Fail rather than resampling, changing channel count, or falling back to WAV if no exact match exists.
- If several exact matches exist, prefer native sample formats in this order: `f32`, signed integer (`i16` where available), then unsigned integer (`u16` where available).
- Convert the validated floating-point render to the selected device-native sample format and enqueue all samples in order, duplicating the mono render into two channels when the render is stereo as already represented by the renderer/output model.
- Keep the stream alive and block until the complete render has played, then exit successfully.
- Report missing devices, unsupported exact configurations, stream construction failures, and runtime stream errors to stderr with nonzero exit status.
- Treat the score’s `bits` setting as relevant to WAV output only; playback uses the device’s selected native format.

## 3. Existing behavior to preserve

- Input resolution first checks the exact supplied path, then appends `.ln` only for a missing extensionless path.
- Source diagnostics include the input path and source line when available.
- Score processing remains top-to-bottom with mutable slots and timing settings.
- Rendering remains deterministic and produces a validated floating-point mix in `[-1.0, 1.0]`.
- `sr` and `ch` remain constrained by the existing score rules (`sr` positive and `ch` equal to 1 or 2); WAV remains signed 16-bit PCM.
- Existing atomic WAV semantics and output conversion remain covered by their current tests.

## 4. Proposed architecture

### CLI argument parsing

Replace the current one-argument check in `src/main.rs` with a small standard-library parser, or a focused parser module, that returns the input path and optional output path. Keep the dependency footprint minimal because the command has only one option. Separate argument parsing from compilation/output dispatch so both branches are independently testable.

### Compilation boundary

Factor source loading, diagnostic mapping, and `linenoise::render` invocation into a shared path used by both output modes. The renderer must finish and validate before either WAV writing or device setup begins.

### WAV branch

Change `wav::write` to receive the exact parsed output path. Retain its temporary-file-in-destination-directory strategy, cleanup on all failures, and replacement only after finalization. Remove the old implicit input-derived output-path behavior from the CLI path, while retaining or deleting the helper and tests according to the final API needs.

### Playback module

Add a playback module responsible for:

1. Obtaining the default CPAL output device.
2. Enumerating supported output configurations.
3. Selecting an exact `channels`/`sample_rate` match with the stated sample-format preference.
4. Converting the render’s `f64` samples to the selected CPAL sample type without clipping or normalization; range validation has already occurred.
5. Creating an output stream with a callback that drains the rendered interleaved sample buffer and supplies silence only after the expected data has been consumed.
6. Waiting until all frames have been submitted and the stream has completed at least one subsequent callback/buffer of silence. The callback signals completion only after this drain margin, and synchronization also surfaces callback/runtime errors. This provides a portable callback-lifecycle completion guarantee without claiming that audio has physically finished propagating from the speakers.
7. Dropping the stream after completion and returning a contextual error for any device or stream failure.

The module should isolate CPAL-specific operations behind small testable helpers. The exact CPAL callback and completion strategy must account for callback scheduling so the process cannot exit before the final samples have reached the device.

### Dependency and platform handling

Add a compatible CPAL release to `Cargo.toml` and update the lockfile. Use CPAL’s supported native sample formats rather than forcing the WAV `bits` setting onto the device. Keep platform-specific device behavior behind the playback module and make compilation/tests that do not require hardware deterministic.

## 5. Testing strategy

### CLI tests

Update existing end-to-end tests so the default invocation no longer expects an implicitly derived WAV. Add tests for:

- Explicit output with `-o` before and after the input.
- Exact output-path preservation, including paths without a `.wav` extension.
- Successful replacement of an existing explicit destination.
- Compilation/render failure leaving an existing explicit destination unchanged and creating no partial file.
- Default playback dispatch without requiring hardware, through an injectable/fake playback boundary.
- Argument errors, missing `-o` value, repeated `-o`, unknown options, and extra positional arguments.
- Continued extensionless input fallback.

### Playback unit tests

Test supported-configuration selection with synthetic CPAL configuration data, including exact sample-rate/channel matching, rejection of near matches, and the `f32`/`i16`/`u16` preference. Test conversion of representative `-1.0`, `0.0`, and `1.0` samples for each supported native format and preservation of interleaved frame order.

### Hardware-dependent coverage

Do not make normal CI depend on an installed audio device. Keep actual stream creation/playback as a manual or explicitly opted-in integration test. Where practical, test stream lifecycle and runtime-error propagation through a fake backend or a narrowly defined playback trait.

### Regression coverage

Run the existing unit and integration suite, including parser/evaluator/render tests, WAV metadata and PCM tests, and the example smoke test adapted to invoke `-o` explicitly.

## 6. Implementation sequence

1. Define the new CLI argument model and update usage/error behavior.
2. Refactor shared source loading/rendering and dispatch explicit WAV versus playback output.
3. Update WAV path handling and existing CLI tests for opt-in exact output paths.
4. Add CPAL dependency and a playback backend abstraction.
5. Implement exact device configuration discovery and sample-format preference.
6. Implement native-format conversion, stream callbacks, completion waiting, and runtime-error propagation.
7. Add hardware-independent playback tests and opt-in/manual device coverage.
8. Update README and examples to document the new invocation behavior.
9. Run formatting, linting, unit tests, integration tests, and a manual playback smoke test where an output device is available.

## 7. Completion criteria

The change is complete when:

- `ln input.ln` never creates a WAV and plays the fully rendered result through the default device when an exact device configuration is available.
- `ln input.ln -o path` and `ln -o path input.ln` write only to the exact requested path and never play.
- Compilation, rendering, WAV, and playback failures have clear nonzero-exit diagnostics.
- Existing destinations are protected from failed compilation/rendering/output attempts.
- Playback requires exact `sr` and `ch`, uses a supported native sample format, waits through the callback completion and one silent drain buffer, and reports stream errors. The completion guarantee applies to CPAL callback processing rather than physical speaker propagation.
- Automated tests do not require audio hardware, and the existing score/render behavior remains regression-tested.
