//! Stable reports without machine metadata. All JSON strings are escaped, and
//! wide accumulated counters are decimal strings to avoid JavaScript rounding.
use crate::analysis::WorkCounters;
use crate::statistics::Counter;
use crate::{Analysis, Comparison};
use std::io::{self, Write};

fn string(out: &mut impl Write, value: &str) -> io::Result<()> {
    out.write_all(b"\"")?;
    for character in value.chars() {
        match character {
            '"' => out.write_all(b"\\\"")?,
            '\\' => out.write_all(b"\\\\")?,
            '\n' => out.write_all(b"\\n")?,
            '\r' => out.write_all(b"\\r")?,
            '\t' => out.write_all(b"\\t")?,
            c if c <= '\u{1f}' => write!(out, "\\u{:04x}", c as u32)?,
            c => write!(out, "{c}")?,
        }
    }
    out.write_all(b"\"")
}

fn counter(out: &mut impl Write, value: Counter, count: usize) -> io::Result<()> {
    write!(
        out,
        "{{\"sum\":\"{}\",\"maximum\":{},\"nonzero_frames\":{},\"mean\":{:.6}}}",
        value.sum,
        value.maximum,
        value.nonzero,
        value.mean(count)
    )
}

fn work(out: &mut impl Write, counters: &WorkCounters, count: usize) -> io::Result<()> {
    out.write_all(b"{")?;
    for (index, (name, value)) in [
        ("present_us", counters.present),
        ("prepare_us", counters.prepare),
        ("gpu_wait_us", counters.gpu_wait),
        ("pipeline_wait_us", counters.pipeline_wait),
        ("copied_bytes", counters.copied),
        ("copyback_bytes", counters.copyback),
        ("draws", counters.draws),
        ("pipelines", counters.pipelines),
    ]
    .into_iter()
    .enumerate()
    {
        if index != 0 {
            out.write_all(b",")?;
        }
        string(out, name)?;
        out.write_all(b":")?;
        counter(out, value, count)?;
    }
    out.write_all(b"}")
}

pub fn analysis_json(mut out: impl Write, analysis: &Analysis) -> io::Result<()> {
    out.write_all(b"{\"schema\":\"kovak-benchmark-1\",\"build\":")?;
    string(&mut out, &analysis.header.build)?;
    write!(
        out,
        ",\"complete\":{},\"frames_read\":{},\"frames_selected\":{},\"frames_excluded\":{},\"sequence_gaps\":{},\"selected_gaps\":{},\"span_us\":{},",
        analysis.complete(),
        analysis.read_frames,
        analysis.count(),
        analysis.excluded_frames,
        analysis.sequence_gaps,
        analysis.selected_gaps,
        analysis.span_us()
    )?;
    out.write_all(b"\"coverage\":")?;
    match analysis.coverage() {
        Some(value) => write!(out, "{value:.9},")?,
        None => out.write_all(b"null,")?,
    }
    write!(
        out,
        "\"selection\":{{\"skip_us\":{},\"duration_us\":",
        analysis.config.skip_us
    )?;
    match analysis.config.duration_us {
        Some(value) => write!(out, "{value}")?,
        None => out.write_all(b"null")?,
    }
    write!(
        out,
        ",\"include_startup\":{},\"target_fps\":{},\"hitch_us\":{},\"bucket_us\":{}}},\"footer\":",
        analysis.config.include_startup,
        analysis.config.target_fps,
        analysis.config.hitch_us,
        analysis.config.bucket_us
    )?;
    if let Some(footer) = analysis.footer {
        write!(
            out,
            "{{\"submitted\":{},\"written\":{},\"dropped\":{}}}",
            footer.submitted, footer.written, footer.dropped
        )?;
    } else {
        out.write_all(b"null")?;
    }
    out.write_all(b",\"intervals\":")?;
    if let Some(stats) = &analysis.statistics {
        write!(
            out,
            "{{\"count\":{},\"total_us\":\"{}\",\"minimum_us\":{},\"maximum_us\":{},\"mean_us\":{:.6},\"standard_deviation_us\":{:.6},\"p50_us\":{},\"p90_us\":{},\"p95_us\":{},\"p99_us\":{},\"p999_us\":{},\"average_fps\":{:.6},\"low_1_percent_fps\":{:.6},\"low_01_percent_fps\":{:.6}}}",
            stats.count,
            stats.total_us,
            stats.minimum_us,
            stats.maximum_us,
            stats.mean_us,
            stats.standard_deviation_us,
            stats.p50_us,
            stats.p90_us,
            stats.p95_us,
            stats.p99_us,
            stats.p999_us,
            stats.average_fps,
            stats.low_1_percent_fps,
            stats.low_01_percent_fps
        )?;
    } else {
        out.write_all(b"null")?;
    }
    write!(
        out,
        ",\"over_budget\":[{},{},{}],\"hitch_frames\":{},\"hitch_episodes\":{},\"omitted_hitches\":{},\"work_counters\":",
        analysis.over_budget[0],
        analysis.over_budget[1],
        analysis.over_budget[2],
        analysis.hitch_frames,
        analysis.hitch_episodes,
        analysis.omitted_hitches
    )?;
    work(&mut out, &analysis.work, analysis.count())?;
    out.write_all(b",\"timeline\":[")?;
    for (index, bucket) in analysis.timeline.iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        write!(
            out,
            "{{\"index\":{},\"start_us\":{},\"frames\":{},\"interval_sum_us\":\"{}\",\"maximum_us\":{},\"average_fps\":{:.6},\"over_budget\":{},\"hitch_frames\":{},\"work_counters\":",
            bucket.index,
            bucket.start_us,
            bucket.frames,
            bucket.interval_sum_us,
            bucket.maximum_us,
            bucket.average_fps(),
            bucket.over_budget,
            bucket.hitches
        )?;
        work(&mut out, &bucket.work, bucket.frames as usize)?;
        out.write_all(b"}")?;
    }
    out.write_all(b"],\"hitches\":[")?;
    for (index, hitch) in analysis.hitches.iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        write!(
            out,
            "{{\"first_sequence\":{},\"last_sequence\":{},\"start_us\":{},\"end_us\":{},\"frames\":{},\"maximum_us\":{},\"duration_us\":\"{}\",\"work_counters\":",
            hitch.first_sequence,
            hitch.last_sequence,
            hitch.start_us,
            hitch.end_us,
            hitch.frames,
            hitch.maximum_us,
            hitch.duration_us
        )?;
        work(&mut out, &hitch.work, hitch.frames as usize)?;
        out.write_all(b"}")?;
    }
    out.write_all(
        b"],\"measurement\":\"application_present_intervals\",\"counter_timings_overlap\":true}\n",
    )
}

pub fn comparison_json(mut out: impl Write, comparison: &Comparison) -> io::Result<()> {
    out.write_all(b"{\"schema\":\"kovak-comparison-1\",\"baseline_build\":")?;
    string(&mut out, &comparison.baseline_build)?;
    out.write_all(b",\"candidate_build\":")?;
    string(&mut out, &comparison.candidate_build)?;
    write!(
        out,
        ",\"tolerance_percent\":{},\"verdict\":",
        comparison.tolerance_percent
    )?;
    string(&mut out, comparison.verdict.name())?;
    write!(
        out,
        ",\"policy\":{{\"minimum_frames\":{},\"minimum_duration_us\":{},\"allow_incomplete\":{},\"allow_dropped\":{}}}",
        comparison.minimum_frames,
        comparison.minimum_duration_us,
        comparison.allow_incomplete,
        comparison.allow_dropped
    )?;
    for (name, quality) in [
        ("baseline_quality", comparison.baseline_quality),
        ("candidate_quality", comparison.candidate_quality),
    ] {
        out.write_all(b",")?;
        string(&mut out, name)?;
        write!(
            out,
            ":{{\"complete\":{},\"selected_frames\":{},\"sequence_gaps\":{},\"writer_dropped\":",
            quality.complete, quality.selected_frames, quality.sequence_gaps
        )?;
        match quality.writer_dropped {
            Some(value) => write!(out, "{value}")?,
            None => out.write_all(b"null")?,
        }
        out.write_all(b"}")?;
    }
    out.write_all(b",\"issues\":[")?;
    for (index, issue) in comparison.issues.iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        string(&mut out, issue)?;
    }
    out.write_all(b"],\"metrics\":[")?;
    for (index, metric) in comparison.metrics.iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        out.write_all(b"{\"metric\":")?;
        string(&mut out, metric.metric)?;
        write!(
            out,
            ",\"baseline\":{:.6},\"candidate\":{:.6},\"improvement_percent\":{:.6},\"verdict\":",
            metric.baseline, metric.candidate, metric.improvement_percent
        )?;
        string(&mut out, metric.verdict.name())?;
        out.write_all(b"}")?;
    }
    out.write_all(b"]}\n")
}

pub fn summary_text(mut out: impl Write, analysis: &Analysis) -> io::Result<()> {
    writeln!(out, "Build: {}", analysis.header.build)?;
    writeln!(
        out,
        "Capture: {} | selected {} of {} frames",
        if analysis.complete() {
            "complete"
        } else {
            "incomplete"
        },
        analysis.count(),
        analysis.read_frames
    )?;
    let Some(stats) = &analysis.statistics else {
        return writeln!(out, "No frames matched the selection.");
    };
    writeln!(
        out,
        "Average: {:.2} FPS | 1% low: {:.2} FPS | 0.1% low: {:.2} FPS",
        stats.average_fps, stats.low_1_percent_fps, stats.low_01_percent_fps
    )?;
    writeln!(
        out,
        "Frame intervals: p50 {:.3} ms | p95 {:.3} ms | p99 {:.3} ms | max {:.3} ms",
        stats.p50_us as f64 / 1000.0,
        stats.p95_us as f64 / 1000.0,
        stats.p99_us as f64 / 1000.0,
        stats.maximum_us as f64 / 1000.0
    )?;
    writeln!(
        out,
        "Over {:.2} FPS budget: {} frames | hitches: {} frames in {} episodes",
        analysis.config.target_fps,
        analysis.over_budget[0],
        analysis.hitch_frames,
        analysis.hitch_episodes
    )?;
    writeln!(
        out,
        "Sequence gaps: {} | writer drops: {}",
        analysis.sequence_gaps,
        analysis
            .footer
            .map(|f| f.dropped.to_string())
            .unwrap_or_else(|| "unknown (no footer)".to_owned())
    )?;
    writeln!(
        out,
        "Intervals measure application presents. Worker timings overlap; generated frames are not counted separately."
    )
}

pub fn comparison_text(mut out: impl Write, comparison: &Comparison) -> io::Result<()> {
    writeln!(
        out,
        "{} -> {}: {} (tolerance {:.2}%)",
        comparison.baseline_build,
        comparison.candidate_build,
        comparison.verdict.name(),
        comparison.tolerance_percent
    )?;
    writeln!(
        out,
        "Quality overrides: allow incomplete={} | allow dropped={}",
        comparison.allow_incomplete, comparison.allow_dropped
    )?;
    for metric in &comparison.metrics {
        writeln!(
            out,
            "{}: {:.3} -> {:.3} | improvement {:+.2}% | {}",
            metric.metric,
            metric.baseline,
            metric.candidate,
            metric.improvement_percent,
            metric.verdict.name()
        )?;
    }
    for issue in &comparison.issues {
        writeln!(out, "Inconclusive: {issue}")?;
    }
    Ok(())
}

pub fn timeline_csv(mut out: impl Write, analysis: &Analysis) -> io::Result<()> {
    writeln!(
        out,
        "bucket,start_us,frames,interval_sum_us,max_interval_us,average_fps,over_budget,hitch_frames,present_us,prepare_us,gpu_wait_us,pipeline_wait_us,copied_bytes,copyback_bytes,draws"
    )?;
    for bucket in &analysis.timeline {
        writeln!(
            out,
            "{},{},{},{},{},{:.6},{},{},{},{},{},{},{},{},{}",
            bucket.index,
            bucket.start_us,
            bucket.frames,
            bucket.interval_sum_us,
            bucket.maximum_us,
            bucket.average_fps(),
            bucket.over_budget,
            bucket.hitches,
            bucket.work.present.sum,
            bucket.work.prepare.sum,
            bucket.work.gpu_wait.sum,
            bucket.work.pipeline_wait.sum,
            bucket.work.copied.sum,
            bucket.work.copyback.sum,
            bucket.work.draws.sum
        )?;
    }
    Ok(())
}

pub fn hitches_csv(mut out: impl Write, analysis: &Analysis) -> io::Result<()> {
    writeln!(
        out,
        "first_sequence,last_sequence,start_us,end_us,frames,max_interval_us,duration_us,present_us,prepare_us,gpu_wait_us,pipeline_wait_us,draws"
    )?;
    for hitch in &analysis.hitches {
        writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{}",
            hitch.first_sequence,
            hitch.last_sequence,
            hitch.start_us,
            hitch.end_us,
            hitch.frames,
            hitch.maximum_us,
            hitch.duration_us,
            hitch.work.present.sum,
            hitch.work.prepare.sum,
            hitch.work.gpu_wait.sum,
            hitch.work.pipeline_wait.sum,
            hitch.work.draws.sum
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
