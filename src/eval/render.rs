//! Audio synthesis: voice rendering, pattern mixing, and score-level bus
//! routing graph execution.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::dsp::{balance, Frame, InstanceCtx};
use crate::error::{Error, Result};
use crate::eval::command::Pattern;
use crate::eval::program::{
    execute_post_bus, execute_program, make_processors, quiet_window_samples, BlockTemplate,
    BusInput, DspTemplate,
};
use crate::eval::signal::{build_post_bus_tracks, SignalTrack, VoiceRefs};
use crate::eval::{Render, RenderOutcome};
use crate::progress::{RenderProgress, Shutdown};
use crate::score::BusBlock;

/// Pattern- or score-relative `send` buffers, keyed by target bus name.
type SendBuffers = Vec<(String, Vec<Frame>)>;

/// One command or bus strip's rendered output in the bus path.
struct CommandOutput {
    /// Primary output buffer (pattern-relative for commands, score-relative for buses).
    buffer: Vec<Frame>,
    /// `send` buffers, keyed by target bus name.
    sends: SendBuffers,
}

/// True when a score uses any score-level bus feature and so needs the graph.
pub(crate) fn uses_score_buses(patterns: &[Pattern], buses: &[BusBlock]) -> bool {
    if !buses.is_empty() {
        return true;
    }
    for pattern in patterns {
        for meta in &pattern.commands {
            if meta.route != "master" || !meta.sends.is_empty() {
                return true;
            }
            let template = &meta.template;
            if !template.post_bus.send_targets.is_empty()
                || !template.pre_bus.bus_reads.is_empty()
                || !template.post_bus.bus_reads.is_empty()
            {
                return true;
            }
        }
    }
    false
}

/// The voice work a command contributes to the render total.
fn command_voice_work(
    pattern: &Pattern,
    index: usize,
    meta: &crate::eval::command::CommandMeta,
    buf_len: usize,
) -> u64 {
    let unison = meta.template.unison.count.max(1) as u64;
    let mut work = 0u64;
    for voice in pattern.voices.iter().filter(|v| v.command == index) {
        let end = voice.end.min(buf_len);
        if end > voice.start {
            work += (end - voice.start) as u64 * unison;
        }
    }
    work
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Render a list of patterns without score-level buses (fast path).
pub(crate) fn render_patterns(
    mut patterns: Vec<Pattern>,
    sample_rate: u32,
    channels: u16,
    sr: f64,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<RenderOutcome> {
    let mut starts: Vec<Option<usize>> = Vec::with_capacity(patterns.len());
    let mut score_time = 0.0f64;
    for pattern in &patterns {
        let start = (score_time * sr).round();
        if start.is_finite() && start >= 0.0 {
            starts.push(Some(start as usize));
        } else {
            starts.push(None);
        }
        score_time += pattern.logical_duration;
    }

    let mut total_work = 0u64;
    for (pattern, start) in patterns.iter().zip(&starts) {
        if start.is_none() {
            continue;
        }
        for (index, meta) in pattern.commands.iter().enumerate() {
            let buf_len = if meta.bus {
                meta.active_end
            } else {
                pattern.rendered_len
            };
            total_work += command_voice_work(pattern, index, meta, buf_len);
            if meta.bus {
                total_work += meta.active_end as u64;
            }
        }
    }
    progress.set_total(total_work);

    // Each pattern already has a worker. Share any remaining capacity.
    let spare_workers = &Mutex::new(worker_count().saturating_sub(patterns.len()));
    let buffers: Vec<Option<(usize, Vec<Frame>)>> = if patterns.len() <= 1 {
        patterns
            .iter_mut()
            .zip(starts)
            .map(|(pattern, start)| match start {
                Some(start) => Ok(Some((
                    start,
                    synthesize_pattern(pattern, sr, start, spare_workers, progress, shutdown)?,
                ))),
                None => Ok(None),
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = patterns
                .iter_mut()
                .zip(starts)
                .map(|(pattern, start)| {
                    scope.spawn(move || match start {
                        Some(start) => Ok(Some((
                            start,
                            synthesize_pattern(
                                pattern,
                                sr,
                                start,
                                spare_workers,
                                progress,
                                shutdown,
                            )?,
                        ))),
                        None => Ok(None),
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("pattern synthesis thread panicked"))
                .collect::<Result<Vec<_>>>()
        })?
    };

    if shutdown.is_shutdown() {
        return Ok(RenderOutcome::Cancelled);
    }

    let mut mix: Vec<Frame> = Vec::new();
    for (start, buffer) in buffers.into_iter().flatten() {
        add_into(&mut mix, start, &buffer);
    }
    let render = finalize_mix(mix, sample_rate, channels)?;
    progress.finish();
    Ok(RenderOutcome::Completed(render))
}

/// Render one committed pattern into a stereo buffer (fast path without
/// score-level buses).
fn synthesize_pattern(
    pattern: &Pattern,
    sample_rate: f64,
    score_start_sample: usize,
    spare_workers: &Mutex<usize>,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<Vec<Frame>> {
    let mut mix = vec![[0.0f64; 2]; pattern.rendered_len];
    let mut floor = 0usize;

    for (index, meta) in pattern.commands.iter().enumerate() {
        if shutdown.is_shutdown() {
            return Ok(mix);
        }
        floor = floor.max(meta.active_end);
        if !meta.bus {
            render_command_voices(
                pattern,
                index,
                sample_rate,
                score_start_sample,
                &mut mix,
                &[],
                spare_workers,
                progress,
                shutdown,
            )?;
            continue;
        }
        let template = &meta.template;
        let mut bus = vec![[0.0f64; 2]; meta.active_end];
        render_command_voices(
            pattern,
            index,
            sample_rate,
            score_start_sample,
            &mut bus,
            &[],
            spare_workers,
            progress,
            shutdown,
        )?;
        if shutdown.is_shutdown() {
            return Ok(mix);
        }
        let (reached, _) = run_post_bus(
            &template.post_bus,
            &meta.post_mods,
            BusInput::Separate(&bus),
            &mut mix,
            meta.active_end,
            meta.max_end,
            meta.quiet_samples,
            score_start_sample,
            sample_rate,
            &[],
            false,
            progress,
            shutdown,
            meta.active_end as u64,
        )?;
        floor = floor.max(reached);
    }

    let final_len = floor.max(last_audible_sample(&mix)).min(mix.len());
    mix.truncate(final_len);
    Ok(mix)
}

/// Render every voice of command `index` into `out` (pattern-relative).
#[allow(clippy::too_many_arguments)]
fn render_command_voices(
    pattern: &Pattern,
    index: usize,
    sample_rate: f64,
    score_start_sample: usize,
    out: &mut [Frame],
    bus_reads: &[&[Frame]],
    spare_workers: &Mutex<usize>,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    let meta = &pattern.commands[index];
    let unison = meta.template.unison;
    for voice in pattern.voices.iter().filter(|v| v.command == index) {
        if shutdown.is_shutdown() {
            return Ok(());
        }
        let end = voice.end.min(out.len());
        if end <= voice.start {
            continue;
        }
        let program = &voice.program;
        let pre = &program.template.pre_bus;
        let count = unison.count.max(1);
        render_unison(
            &mut out[voice.start..end],
            count,
            spare_workers,
            |sub, out| {
                if shutdown.is_shutdown() {
                    return Ok(());
                }
                // Symmetric spread position: 0 for a single sub-voice, else
                // `2k/(N-1) - 1` in `[-1, 1]`.
                let position = if count == 1 {
                    0.0
                } else {
                    2.0 * sub as f64 / (count as f64 - 1.0) - 1.0
                };
                let gain = if meta.bus {
                    let (left, right) = balance(position * unison.spread);
                    [left / count as f64, right / count as f64]
                } else {
                    [1.0, 1.0]
                };
                let pitch_offset =
                    position * unison.detune / 2.0 + if sub >= 1 { unison.transpose } else { 0.0 };
                let phase_offset = sub as f64 * unison.phase / count as f64;
                let refs = VoiceRefs {
                    pitch: Some(&voice.pitch),
                    transpose: Some(&voice.transpose),
                    amp: Some(&voice.amp),
                    gate: voice.gate,
                    pitch_offset,
                };
                let instance = InstanceCtx {
                    sr: sample_rate,
                    voice_index: program.voice_index,
                    unison_index: sub as u64,
                    phase_offset,
                };
                let mut processors = make_processors(&pre.nodes, &instance);
                let mut taps = vec![[0.0f64; 2]; pre.tap_count];
                execute_program(
                    &pre.nodes,
                    &mut processors,
                    &program.mods,
                    &refs,
                    out,
                    voice.start,
                    score_start_sample,
                    sample_rate,
                    gain,
                    &mut taps,
                    &pre.feedback_latches,
                    bus_reads,
                    progress,
                    shutdown,
                )
            },
        )?;
    }
    Ok(())
}

/// Use idle workers for sustained unison notes. Short notes cannot amortize
/// thread startup, and a private stereo buffer is capped at 16 MiB per helper.
/// Mix in sub-voice order, including when earlier notes overlap this one.
fn render_unison(
    out: &mut [Frame],
    count: usize,
    spare_workers: &Mutex<usize>,
    render: impl Fn(usize, &mut [Frame]) -> Result<()> + Sync,
) -> Result<()> {
    let len = out.len();
    let mut first = 0;
    while first < count {
        let remaining = count - first - 1;
        let helpers = if remaining > 0 && (32_768..=1_048_576).contains(&len) {
            let mut available = spare_workers.lock().unwrap();
            let take = (*available).min(remaining);
            *available -= take;
            take
        } else {
            0
        };
        if helpers == 0 {
            render(first, out)?;
        } else {
            let render = &render;
            let result = std::thread::scope(|scope| {
                let handles: Vec<_> = (first + 1..=first + helpers)
                    .map(|sub| {
                        let mut buf = vec![[0.0; 2]; len];
                        scope.spawn(move || {
                            render(sub, &mut buf)?;
                            Ok::<_, Error>(buf)
                        })
                    })
                    .collect();
                render(first, out)?;
                for handle in handles {
                    let buf = handle.join().expect("unison worker panicked")?;
                    for (dst, src) in out.iter_mut().zip(buf) {
                        dst[0] += src[0];
                        dst[1] += src[1];
                    }
                }
                Ok::<_, Error>(())
            });
            *spare_workers.lock().unwrap() += helpers;
            result?;
        }
        first += helpers + 1;
    }
    Ok(())
}

/// Shared post-bus execution helper for both command buses and `@NAME:` strips.
#[allow(clippy::too_many_arguments)]
fn run_post_bus(
    post: &DspTemplate,
    post_mods: &[SignalTrack],
    input: BusInput<'_>,
    out: &mut [Frame],
    active_end: usize,
    max_end: usize,
    quiet_samples: usize,
    score_start_sample: usize,
    sr: f64,
    bus_reads: &[&[Frame]],
    collect_sends: bool,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
    progress_budget: u64,
) -> Result<(usize, SendBuffers)> {
    let refs = VoiceRefs::none();
    let instance = InstanceCtx {
        sr,
        voice_index: 0,
        unison_index: 0,
        phase_offset: 0.0,
    };
    let mut processors = make_processors(&post.nodes, &instance);
    let mut taps = vec![[0.0f64; 2]; post.tap_count];
    let mut send_buffers: Vec<Vec<Frame>> = if collect_sends {
        post.send_targets
            .iter()
            .map(|_| vec![[0.0f64; 2]; max_end])
            .collect()
    } else {
        Vec::new()
    };
    let reached = execute_post_bus(
        &post.nodes,
        &mut processors,
        post_mods,
        &refs,
        input,
        out,
        active_end,
        max_end,
        quiet_samples,
        score_start_sample,
        sr,
        &mut taps,
        &post.feedback_latches,
        bus_reads,
        &mut send_buffers,
        progress,
        shutdown,
        progress_budget,
    )?;
    let mut sends = Vec::new();
    if collect_sends {
        for (target, mut send) in post.send_targets.iter().cloned().zip(send_buffers) {
            trim_silence(&mut send);
            if !send.is_empty() {
                sends.push((target, send));
            }
        }
    }
    Ok((reached, sends))
}

/// Render one command (voices plus optional post-bus) in the bus path.
#[allow(clippy::too_many_arguments)]
fn render_command(
    pattern: &Pattern,
    index: usize,
    sample_rate: f64,
    score_start_sample: usize,
    bus_buffers: &[Vec<Frame>],
    bus_index: &HashMap<String, usize>,
    spare_workers: &Mutex<usize>,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<CommandOutput> {
    if shutdown.is_shutdown() {
        return Ok(CommandOutput {
            buffer: Vec::new(),
            sends: Vec::new(),
        });
    }
    let meta = &pattern.commands[index];
    let template = &meta.template;
    let mut buffer = vec![[0.0f64; 2]; meta.max_end];
    let pre_reads = resolve_bus_reads(&template.pre_bus.bus_reads, bus_buffers, bus_index);
    render_command_voices(
        pattern,
        index,
        sample_rate,
        score_start_sample,
        &mut buffer[..meta.active_end],
        &pre_reads,
        spare_workers,
        progress,
        shutdown,
    )?;
    if template.has_bus {
        if shutdown.is_shutdown() {
            return Ok(CommandOutput {
                buffer: Vec::new(),
                sends: Vec::new(),
            });
        }
        let post_reads = resolve_bus_reads(&template.post_bus.bus_reads, bus_buffers, bus_index);
        let (reached, sends) = run_post_bus(
            &template.post_bus,
            &meta.post_mods,
            BusInput::InPlace,
            &mut buffer,
            meta.active_end,
            meta.max_end,
            meta.quiet_samples,
            score_start_sample,
            sample_rate,
            &post_reads,
            true,
            progress,
            shutdown,
            meta.active_end as u64,
        )?;
        buffer.truncate(reached);
        Ok(CommandOutput { buffer, sends })
    } else {
        let final_len = meta
            .active_end
            .max(last_audible_sample(&buffer))
            .min(buffer.len());
        buffer.truncate(final_len);
        Ok(CommandOutput {
            buffer,
            sends: Vec::new(),
        })
    }
}

/// Render a defined `@NAME:` bus strip from its accumulated input buffer.
#[allow(clippy::too_many_arguments)]
fn render_bus(
    template: &BlockTemplate,
    input: &[Frame],
    active_end: usize,
    sr: f64,
    bus_buffers: &[Vec<Frame>],
    bus_index: &HashMap<String, usize>,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
    bus_budget: u64,
) -> Result<CommandOutput> {
    if shutdown.is_shutdown() {
        return Ok(CommandOutput {
            buffer: Vec::new(),
            sends: Vec::new(),
        });
    }
    if active_end == 0 {
        progress.inc(bus_budget);
        return Ok(CommandOutput {
            buffer: Vec::new(),
            sends: Vec::new(),
        });
    }
    let tail_samples = (template.tail * sr).round() as usize;
    let max_end = active_end + tail_samples;
    let quiet = quiet_window_samples(&template.post_bus.nodes, sr);
    let mut out = vec![[0.0f64; 2]; max_end];
    let post_mods = build_post_bus_tracks(&template.post_bus.mods);
    let post_reads = resolve_bus_reads(&template.post_bus.bus_reads, bus_buffers, bus_index);
    let (reached, sends) = run_post_bus(
        &template.post_bus,
        &post_mods,
        BusInput::Separate(input),
        &mut out,
        active_end,
        max_end,
        quiet,
        0,
        sr,
        &post_reads,
        true,
        progress,
        shutdown,
        bus_budget,
    )?;
    out.truncate(reached);
    Ok(CommandOutput { buffer: out, sends })
}

/// Render a score whose commands and `@bus:` blocks form a routing graph.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_with_buses(
    patterns: Vec<Pattern>,
    buses: &[BusBlock],
    bus_templates: &[BlockTemplate],
    sample_rate: u32,
    channels: u16,
    sr: f64,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<RenderOutcome> {
    let mut starts = Vec::with_capacity(patterns.len());
    let mut score_time = 0.0f64;
    for pattern in &patterns {
        let start = (score_time * sr).round();
        starts.push(if start.is_finite() && start >= 0.0 {
            start as usize
        } else {
            0
        });
        score_time += pattern.logical_duration;
    }

    // Bus list: `master`, defined buses (source order), then referenced-only.
    let mut bus_names: Vec<String> = vec!["master".to_string()];
    let mut bus_def: Vec<Option<usize>> = vec![buses.iter().position(|b| b.name == "master")];
    let mut bus_index: HashMap<String, usize> = HashMap::new();
    bus_index.insert("master".to_string(), 0);
    for (i, bus) in buses.iter().enumerate() {
        if bus_index.contains_key(&bus.name) {
            continue;
        }
        bus_index.insert(bus.name.clone(), bus_names.len());
        bus_names.push(bus.name.clone());
        bus_def.push(Some(i));
    }
    let mut referenced: Vec<String> = Vec::new();
    let note = |name: &str, referenced: &mut Vec<String>| {
        if !bus_index.contains_key(name) && !referenced.iter().any(|n| n == name) {
            referenced.push(name.to_string());
        }
    };
    for pattern in &patterns {
        for meta in &pattern.commands {
            note(&meta.route, &mut referenced);
            for (target, _) in &meta.sends {
                note(target, &mut referenced);
            }
            let t = &meta.template;
            for target in &t.post_bus.send_targets {
                note(target, &mut referenced);
            }
            for name in t
                .pre_bus
                .bus_reads
                .iter()
                .chain(t.post_bus.bus_reads.iter())
            {
                note(name, &mut referenced);
            }
        }
    }
    for (i, bus) in buses.iter().enumerate() {
        let template = &bus_templates[i];
        if bus.name != "master" {
            note(bus.route.as_deref().unwrap_or("master"), &mut referenced);
        }
        for target in &template.post_bus.send_targets {
            note(target, &mut referenced);
        }
        for name in &template.post_bus.bus_reads {
            note(name, &mut referenced);
        }
    }
    for name in referenced {
        bus_index.insert(name.clone(), bus_names.len());
        bus_names.push(name);
        bus_def.push(None);
    }

    // Command nodes, in pattern/command source order.
    let mut command_refs: Vec<(usize, usize)> = Vec::new();
    for (p, pattern) in patterns.iter().enumerate() {
        for c in 0..pattern.commands.len() {
            command_refs.push((p, c));
        }
    }
    let command_count = command_refs.len();
    let node_count = command_count + bus_names.len();

    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut indegree = vec![0usize; node_count];
    let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();
    let mut add_edge =
        |from: usize, to: usize, adjacency: &mut Vec<Vec<usize>>, indegree: &mut Vec<usize>| {
            if seen_edges.insert((from, to)) {
                adjacency[from].push(to);
                indegree[to] += 1;
            }
        };

    let mut cmd_node = 0usize;
    for pattern in &patterns {
        for meta in &pattern.commands {
            let node = cmd_node;
            cmd_node += 1;
            if let Some(&dest) = bus_index.get(&meta.route) {
                add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
            }
            for (target, _) in &meta.sends {
                if let Some(&dest) = bus_index.get(target) {
                    add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
                }
            }
            let t = &meta.template;
            for target in &t.post_bus.send_targets {
                if let Some(&dest) = bus_index.get(target) {
                    add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
                }
            }
            for name in t
                .pre_bus
                .bus_reads
                .iter()
                .chain(t.post_bus.bus_reads.iter())
            {
                if let Some(&src) = bus_index.get(name) {
                    add_edge(command_count + src, node, &mut adjacency, &mut indegree);
                }
            }
        }
    }
    for (b, bus) in buses.iter().enumerate() {
        let node = command_count + bus_index[&bus.name];
        let template = &bus_templates[b];
        if bus.name != "master" {
            let dest = bus.route.as_deref().unwrap_or("master");
            if let Some(&d) = bus_index.get(dest) {
                add_edge(node, command_count + d, &mut adjacency, &mut indegree);
            }
        }
        for target in &template.post_bus.send_targets {
            if let Some(&d) = bus_index.get(target) {
                add_edge(node, command_count + d, &mut adjacency, &mut indegree);
            }
        }
        for name in &template.post_bus.bus_reads {
            if let Some(&s) = bus_index.get(name) {
                add_edge(command_count + s, node, &mut adjacency, &mut indegree);
            }
        }
    }

    // Kahn's topological sort grouped into parallel waves.
    let mut waves: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = (0..node_count)
        .filter(|&node| indegree[node] == 0)
        .collect();
    let mut visited = 0usize;
    while !current.is_empty() {
        visited += current.len();
        let mut next_wave = Vec::new();
        for &node in &current {
            for &next in &adjacency[node] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    next_wave.push(next);
                }
            }
        }
        next_wave.sort_unstable();
        waves.push(std::mem::replace(&mut current, next_wave));
    }
    if visited != node_count {
        let bad = (0..node_count)
            .find(|&node| indegree[node] > 0)
            .unwrap_or(0);
        let (name, line) = if bad >= command_count {
            let b = bad - command_count;
            let line = bus_def[b].map(|def| buses[def].line);
            (bus_names[b].clone(), line)
        } else {
            let (p, c) = command_refs[bad];
            (
                patterns[p].commands[c].route.clone(),
                Some(patterns[p].commands[c].line),
            )
        };
        let message = format!("cyclic bus routing involving '@{}'", name);
        return Err(match line {
            Some(line) => Error::at(line, message),
            None => Error::new(message),
        });
    }

    // Total work is computed only after the graph is known valid, so a cyclic
    // routing error never flashes a bar.
    let score_samples = patterns
        .iter()
        .zip(&starts)
        .map(|(pattern, start)| start + pattern.rendered_len)
        .max()
        .unwrap_or(0);
    let bus_budget = score_samples.max(1) as u64;
    let mut total_work = 0u64;
    for &(p, c) in &command_refs {
        let meta = &patterns[p].commands[c];
        let buf_len = if meta.template.has_bus {
            meta.active_end
        } else {
            meta.max_end
        };
        total_work += command_voice_work(&patterns[p], c, meta, buf_len);
        if meta.template.has_bus {
            total_work += meta.active_end as u64;
        }
    }
    for defined in bus_def.iter() {
        if defined.is_some() {
            total_work += bus_budget;
        }
    }
    progress.set_total(total_work);

    let mut bus_buffers: Vec<Vec<Frame>> = vec![Vec::new(); bus_names.len()];
    let mut bus_active: Vec<usize> = vec![0; bus_names.len()];
    let max_workers = worker_count();

    for wave in &waves {
        if shutdown.is_shutdown() {
            return Ok(RenderOutcome::Cancelled);
        }
        let workers = max_workers.min(wave.len());
        let spare_workers = Mutex::new(max_workers - workers);
        let eval_node = |node: usize| -> Result<Option<CommandOutput>> {
            if shutdown.is_shutdown() {
                return Ok(None);
            }
            if node < command_count {
                let (p, c) = command_refs[node];
                Ok(Some(render_command(
                    &patterns[p],
                    c,
                    sr,
                    starts[p],
                    &bus_buffers,
                    &bus_index,
                    &spare_workers,
                    progress,
                    shutdown,
                )?))
            } else {
                let b = node - command_count;
                let Some(def) = bus_def[b] else {
                    return Ok(None);
                };
                let template = &bus_templates[def];
                let max_read = template
                    .post_bus
                    .bus_reads
                    .iter()
                    .filter_map(|name| bus_index.get(name))
                    .map(|&index| bus_active[index])
                    .max()
                    .unwrap_or(0);
                let active_end = bus_active[b].max(max_read);
                Ok(Some(render_bus(
                    template,
                    &bus_buffers[b],
                    active_end,
                    sr,
                    &bus_buffers,
                    &bus_index,
                    progress,
                    shutdown,
                    bus_budget,
                )?))
            }
        };

        let results: Vec<Option<CommandOutput>> = if workers <= 1 {
            wave.iter()
                .map(|&node| eval_node(node))
                .collect::<Result<Vec<_>>>()?
        } else {
            let next = AtomicUsize::new(0);
            let batches = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..workers)
                    .map(|_| {
                        scope.spawn(|| -> Result<Vec<(usize, Option<CommandOutput>)>> {
                            let mut local = Vec::new();
                            loop {
                                let slot = next.fetch_add(1, Ordering::Relaxed);
                                if slot >= wave.len() {
                                    *spare_workers.lock().unwrap() += 1;
                                    break;
                                }
                                local.push((slot, eval_node(wave[slot])?));
                            }
                            Ok(local)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("bus wave worker panicked"))
                    .collect::<Result<Vec<_>>>()
            })?;
            let mut ordered: Vec<Option<CommandOutput>> = (0..wave.len()).map(|_| None).collect();
            for batch in batches {
                for (slot, output) in batch {
                    ordered[slot] = output;
                }
            }
            ordered
        };

        if shutdown.is_shutdown() {
            return Ok(RenderOutcome::Cancelled);
        }

        for (&node, output) in wave.iter().zip(results) {
            let Some(output) = output else {
                continue;
            };
            if node < command_count {
                let (p, c) = command_refs[node];
                let meta = &patterns[p].commands[c];
                let start = starts[p];
                if let Some(&dest) = bus_index.get(&meta.route) {
                    add_into(&mut bus_buffers[dest], start, &output.buffer);
                    bus_active[dest] = bus_active[dest].max(start + output.buffer.len());
                }
                for (target, gain) in &meta.sends {
                    if let Some(&dest) = bus_index.get(target) {
                        add_scaled_into(&mut bus_buffers[dest], start, &output.buffer, *gain);
                        bus_active[dest] = bus_active[dest].max(start + output.buffer.len());
                    }
                }
                for (target, send) in &output.sends {
                    if let Some(&dest) = bus_index.get(target) {
                        add_into(&mut bus_buffers[dest], start, send);
                        bus_active[dest] = bus_active[dest].max(start + send.len());
                    }
                }
            } else {
                let b = node - command_count;
                let Some(def) = bus_def[b] else {
                    continue;
                };
                if output.buffer.is_empty() && output.sends.is_empty() {
                    continue;
                }
                if bus_names[b] != "master" {
                    let dest = buses[def].route.as_deref().unwrap_or("master");
                    if let Some(&d) = bus_index.get(dest) {
                        add_into(&mut bus_buffers[d], 0, &output.buffer);
                        bus_active[d] = bus_active[d].max(output.buffer.len());
                    }
                }
                let reached = output.buffer.len();
                bus_buffers[b] = output.buffer;
                bus_active[b] = reached;
                for (target, send) in &output.sends {
                    if let Some(&d) = bus_index.get(target) {
                        add_into(&mut bus_buffers[d], 0, send);
                        bus_active[d] = bus_active[d].max(send.len());
                    }
                }
            }
        }
    }

    // The final mix is `@master`'s output.
    if shutdown.is_shutdown() {
        return Ok(RenderOutcome::Cancelled);
    }
    let mut mix = std::mem::take(&mut bus_buffers[0]);
    let master_active = bus_active[0];
    if mix.len() < master_active {
        mix.resize(master_active, [0.0; 2]);
    }
    let final_len = master_active.max(last_audible_sample(&mix)).min(mix.len());
    mix.truncate(final_len);
    let render = finalize_mix(mix, sample_rate, channels)?;
    progress.finish();
    Ok(RenderOutcome::Completed(render))
}

/// Validate sample bounds and convert the stereo mix to the requested channel
/// layout (`ch=1` downmixes; `ch=2` interleaves `[L, R]`).
fn finalize_mix(mix: Vec<Frame>, sample_rate: u32, channels: u16) -> Result<Render> {
    for (index, frame) in mix.iter().enumerate() {
        for (channel, sample) in frame.iter().enumerate() {
            if !sample.is_finite() || *sample < -1.0 || *sample > 1.0 {
                return Err(Error::new(format!(
                    "mix sample {} channel {} is out of range ({})",
                    index, channel, sample
                )));
            }
        }
    }
    let mut samples = Vec::with_capacity(mix.len() * channels as usize);
    for frame in &mix {
        if channels == 2 {
            samples.push(frame[0]);
            samples.push(frame[1]);
        } else {
            samples.push(0.5 * (frame[0] + frame[1]));
        }
    }
    Ok(Render {
        samples,
        sample_rate,
        channels,
    })
}

fn last_audible_sample(buffer: &[Frame]) -> usize {
    buffer
        .iter()
        .rposition(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        .map(|index| index + 1)
        .unwrap_or(0)
}

fn trim_silence(buffer: &mut Vec<Frame>) {
    buffer.truncate(last_audible_sample(buffer));
}

fn add_into(buffer: &mut Vec<Frame>, start: usize, source: &[Frame]) {
    if source.is_empty() {
        return;
    }
    let end = start.saturating_add(source.len());
    if buffer.len() < end {
        buffer.resize(end, [0.0; 2]);
    }
    for (offset, frame) in source.iter().enumerate() {
        buffer[start + offset][0] += frame[0];
        buffer[start + offset][1] += frame[1];
    }
}

fn add_scaled_into(buffer: &mut Vec<Frame>, start: usize, source: &[Frame], gain: f64) {
    if source.is_empty() {
        return;
    }
    let end = start + source.len();
    if buffer.len() < end {
        buffer.resize(end, [0.0; 2]);
    }
    for (offset, frame) in source.iter().enumerate() {
        buffer[start + offset][0] += frame[0] * gain;
        buffer[start + offset][1] += frame[1] * gain;
    }
}

fn resolve_bus_reads<'a>(
    names: &[String],
    bus_buffers: &'a [Vec<Frame>],
    bus_index: &HashMap<String, usize>,
) -> Vec<&'a [Frame]> {
    names
        .iter()
        .map(|name| {
            bus_index
                .get(name)
                .map(|&index| bus_buffers[index].as_slice())
                .unwrap_or(&[])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unison_preserves_accumulation_order_and_returns_workers() {
        // Add to an existing note. A different grouping of these contributions
        // changes the rounding, even if the same voices are rendered.
        let run = |workers| {
            let spare = Mutex::new(workers);
            let mut out = vec![[1.0, -1.0]; 32_769];
            render_unison(&mut out, 4, &spare, |sub, buf| {
                let v = [1e-16, -1.0, 0.25, 0.125][sub];
                for frame in buf {
                    frame[0] += v;
                    frame[1] -= v;
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(spare.into_inner().unwrap(), workers);
            out
        };
        let serial = run(0);
        assert_eq!(serial, run(1));
        assert_eq!(serial, run(3));
    }

    #[test]
    fn unison_propagates_first_failure_and_releases_capacity() {
        let spare = Mutex::new(2);
        let mut out = vec![[0.0; 2]; 32_768];
        let err = render_unison(&mut out, 3, &spare, |sub, _| {
            if sub == 0 {
                Ok(())
            } else {
                Err(Error::at(sub, "test"))
            }
        })
        .unwrap_err();
        assert_eq!(err.line, Some(1));
        assert_eq!(spare.into_inner().unwrap(), 2);
    }
}
