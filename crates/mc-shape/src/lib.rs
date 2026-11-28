//! Tool-output shaping for `minimal code`.
//!
//! Pure, process-free transformations over captured command output: ANSI/OSC
//! stripping, carriage-return progress normalisation, duplicate collapsing,
//! tool-specific compression, head/tail elision and secret redaction (PLAN
//! §7.5, §19.6). Every transformation records its before/after byte and line
//! counts so the token ledger can charge or credit it.
//!
//! Per law L15, only output the model will never need verbatim is compressed;
//! the head/tail step always leaves a `out://N:A-B` recovery handle.

pub mod compress;
pub mod pipeline;
pub mod redact;

#[cfg(test)]
mod fixtures;

/// Status of a captured command, used to render the header line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    /// The command exited with this status code.
    Exited(i32),
    /// A background job is still running.
    Running { job: u32 },
}

/// Render the leading line: `exit 1 · 12.4s` or `job 3 running · 15s`.
pub fn format_header(status: RunStatus, elapsed_secs: f64) -> String {
    let secs = format_elapsed(elapsed_secs);
    match status {
        RunStatus::Exited(code) => format!("exit {code} · {secs}"),
        RunStatus::Running { job } => format!("job {job} running · {secs}"),
    }
}

fn format_elapsed(secs: f64) -> String {
    if secs.is_finite() && (secs - secs.round()).abs() < 1e-9 {
        format!("{}s", secs.max(0.0).round() as u64)
    } else {
        format!("{secs:.1}s")
    }
}

/// Immutable input to [`shape`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapingRequest<'a> {
    /// Merged stdout+stderr, in arrival order.
    pub output: &'a str,
    /// Exit status, or the running background job.
    pub status: RunStatus,
    /// Wall-clock seconds the command ran for.
    pub elapsed_secs: f64,
    /// Artifact id for the elision handle (`out://17`).
    pub artifact_id: &'a str,
    /// Command line (argv joined by spaces); used to select a compressor.
    pub command: Option<&'a str>,
}

/// Which transformation a [`StepSaving`] describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    StripAnsi,
    NormalizeCr,
    Redact,
    Collapse,
    Compress,
    HeadTail,
}

impl Step {
    /// Stable snake-case name for the ledger.
    pub fn name(self) -> &'static str {
        match self {
            Self::StripAnsi => "strip_ansi",
            Self::NormalizeCr => "normalize_cr",
            Self::Redact => "redact",
            Self::Collapse => "collapse_duplicates",
            Self::Compress => "compress",
            Self::HeadTail => "head_tail",
        }
    }
}

/// One recorded transformation, measured in bytes and lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepSaving {
    pub step: Step,
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub lines_before: usize,
    pub lines_after: usize,
}

impl StepSaving {
    pub fn bytes_saved(&self) -> usize {
        self.bytes_before.saturating_sub(self.bytes_after)
    }

    pub fn lines_saved(&self) -> usize {
        self.lines_before.saturating_sub(self.lines_after)
    }
}

/// All step savings, in pipeline order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShapingReport {
    pub steps: Vec<StepSaving>,
}

impl ShapingReport {
    pub fn bytes_saved(&self) -> usize {
        self.steps.iter().map(StepSaving::bytes_saved).sum()
    }

    pub fn lines_saved(&self) -> usize {
        self.steps.iter().map(StepSaving::lines_saved).sum()
    }
}

/// Header line plus the shaped body, with its ledger report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapedOutput {
    pub text: String,
    pub report: ShapingReport,
}

fn record(report: &mut ShapingReport, step: Step, before: &str, after: &str) {
    report.steps.push(StepSaving {
        step,
        bytes_before: before.len(),
        bytes_after: after.len(),
        lines_before: pipeline::count_lines(before),
        lines_after: pipeline::count_lines(after),
    });
}

/// Run the full shaping pipeline. No I/O, no process spawning.
pub fn shape(req: &ShapingRequest<'_>) -> ShapedOutput {
    let mut body = req.output.to_string();
    let mut report = ShapingReport::default();

    let next = pipeline::strip_ansi(&body);
    record(&mut report, Step::StripAnsi, &body, &next);
    body = next;

    let next = pipeline::normalize_cr(&body);
    record(&mut report, Step::NormalizeCr, &body, &next);
    body = next;

    let next = redact::redact_secrets(&body).text;
    record(&mut report, Step::Redact, &body, &next);
    body = next;

    let next = pipeline::collapse_duplicates(&body);
    record(&mut report, Step::Collapse, &body, &next);
    body = next;

    let compressor = compress::select_compressor(req.command, &body);
    let next = compressor.compress(&body);
    record(&mut report, Step::Compress, &body, &next);
    body = next;

    let next = pipeline::head_tail(&body, req.artifact_id);
    record(&mut report, Step::HeadTail, &body, &next);
    body = next;

    let mut text = format_header(req.status, req.elapsed_secs);
    text.push('\n');
    text.push_str(&body);

    ShapedOutput { text, report }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn header_formats() {
        assert_eq!(format_header(RunStatus::Exited(1), 12.4), "exit 1 · 12.4s");
        assert_eq!(format_header(RunStatus::Exited(0), 15.0), "exit 0 · 15s");
        assert_eq!(
            format_header(RunStatus::Running { job: 3 }, 15.0),
            "job 3 running · 15s"
        );
    }

    #[test]
    fn shape_records_every_step_with_header() {
        let req = ShapingRequest {
            output: CARGO_BUILD_NOISE,
            status: RunStatus::Exited(101),
            elapsed_secs: 1.26,
            artifact_id: "17",
            command: Some("cargo build"),
        };
        let out = shape(&req);
        assert!(out.text.starts_with("exit 101 · 1.3s\n"));
        assert_eq!(out.report.steps.len(), 6);
        assert_eq!(out.report.steps[0].step, Step::StripAnsi);
        assert_eq!(out.report.steps[5].step, Step::HeadTail);
        assert!(out.report.steps[4].bytes_saved() > 0); // cargo noise dropped
        assert!(out.text.contains("error[E0308]"));
        assert!(!out.text.contains("Compiling mc-shape"));
    }

    #[test]
    fn generic_unknown_command_passes_through() {
        let req = ShapingRequest {
            output: "hello\nworld\n",
            status: RunStatus::Exited(0),
            elapsed_secs: 0.0,
            artifact_id: "9",
            command: Some("echo hello"),
        };
        let out = shape(&req);
        assert_eq!(out.text, "exit 0 · 0s\nhello\nworld\n");
    }

    #[test]
    fn report_totals_match_steps() {
        let req = ShapingRequest {
            output: ANSI_PROGRESS,
            status: RunStatus::Exited(0),
            elapsed_secs: 2.0,
            artifact_id: "4",
            command: None,
        };
        let out = shape(&req);
        let bytes: usize = out.report.steps.iter().map(StepSaving::bytes_saved).sum();
        let lines: usize = out.report.steps.iter().map(StepSaving::lines_saved).sum();
        assert_eq!(out.report.bytes_saved(), bytes);
        assert_eq!(out.report.lines_saved(), lines);
    }
}
