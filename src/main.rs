use crossterm::event::{self, Event, KeyCode};
use crossterm::{
    ExecutableCommand,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use nvml_wrapper::Nvml;
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Style},
    widgets::{Block, Borders, Gauge},
};
use std::io::Result;
use std::io::stdout;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use sysinfo::System;

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;

#[derive(Default)]
struct SystemMetrics {
    cpu_usage: f32,
    ram_used_bytes: u64,
    ram_total_bytes: u64,
    gpu_usage: u32,
    gpu_mem_used: u64,
    gpu_mem_total: u64,
}

/// Fraction `used / total` for a gauge, clamped to `0.0..=1.0`.
///
/// `Gauge::ratio` panics outside that range, and `total` is 0 before the first sample.
fn usage_ratio(used: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    let ratio = used as f64 / total as f64;
    ratio.clamp(0.0, 1.0)
}

/// Fraction for a gauge from a 0-100 percentage, clamped to `0.0..=1.0`.
fn percent_ratio(percent: f64) -> f64 {
    let ratio = percent / 100.0;
    ratio.clamp(0.0, 1.0)
}

fn render(frame: &mut Frame, metrics: &SystemMetrics) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(25), // CPU
            Constraint::Percentage(25), // RAM
            Constraint::Percentage(25), // GPU Util
            Constraint::Percentage(25), // GPU Mem
        ])
        .split(frame.area());

    // # CPU
    let cpu_gauge = Gauge::default()
        .block(Block::default().title(" CPU Usage ").borders(Borders::ALL))
        .gauge_style(Style::default().fg(Color::Green))
        .ratio(percent_ratio(f64::from(metrics.cpu_usage)));

    // # RAM
    let ram_used_gib = metrics.ram_used_bytes as f64 / BYTES_PER_GIB;
    let ram_total_gib = metrics.ram_total_bytes as f64 / BYTES_PER_GIB;
    let ram_label = format!(" RAM Usage ({ram_used_gib:.1} / {ram_total_gib:.1} GiB) ");

    let ram_gauge = Gauge::default()
        .block(Block::default().title(ram_label).borders(Borders::ALL))
        .gauge_style(Style::default().fg(Color::Cyan))
        .ratio(usage_ratio(metrics.ram_used_bytes, metrics.ram_total_bytes));

    // # GPU
    let gpu = Gauge::default()
        .block(
            Block::default()
                .title(" GPU Processor ")
                .borders(Borders::ALL),
        )
        .gauge_style(Style::default().fg(Color::Magenta))
        .ratio(percent_ratio(f64::from(metrics.gpu_usage)));
    let gpu_mem_used_mib = metrics.gpu_mem_used as f64 / BYTES_PER_MIB;
    let gpu_mem_total_mib = metrics.gpu_mem_total as f64 / BYTES_PER_MIB;
    let gpu_mem_title = format!(" GPU Memory ({gpu_mem_used_mib:.0}/{gpu_mem_total_mib:.0} MiB) ");
    let gpu_mem = Gauge::default()
        .block(Block::default().title(gpu_mem_title).borders(Borders::ALL))
        .gauge_style(Style::default().fg(Color::Red))
        .ratio(usage_ratio(metrics.gpu_mem_used, metrics.gpu_mem_total));

    frame.render_widget(cpu_gauge, chunks[0]);
    frame.render_widget(ram_gauge, chunks[1]);
    frame.render_widget(gpu, chunks[2]);
    frame.render_widget(gpu_mem, chunks[3]);
}

fn main() -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut current_metrics = SystemMetrics::default();

    // Background thread
    thread::spawn(move || {
        let mut sys = System::new_all().expect("Failed to initialize system metrics");
        // Attempt to initialize NVML.
        // .ok() converts a Result (Ok/Err) into an Option (Some/None).
        // If it fails (no Nvidia GPU/drivers), nvml becomes None. It will NOT crash.
        let nvml = Nvml::init().ok();

        loop {
            sys.refresh_cpu_usage();
            sys.refresh_memory();

            let mut gpu_usage = 0;
            let mut gpu_mem_used = 0;
            let mut gpu_mem_total = 1; // Prevent division by zero later

            // Query Nvidia API safely
            if let Some(n) = &nvml {
                // n is a reference to the initialized Nvml struct
                if let Ok(device) = n.device_by_index(0) {
                    // Get first GPU
                    if let Ok(util) = device.utilization_rates() {
                        gpu_usage = util.gpu;
                    }
                    if let Ok(mem) = device.memory_info() {
                        gpu_mem_used = mem.used;
                        gpu_mem_total = mem.total;
                    }
                }
            }

            let metrics = SystemMetrics {
                cpu_usage: sys.global_cpu_usage(),
                ram_used_bytes: sys.used_memory(),
                ram_total_bytes: sys.total_memory(),
                gpu_usage,
                gpu_mem_used,
                gpu_mem_total,
            };

            // Send the data. If the UI thread has closed, break the loop.
            if tx.send(metrics).is_err() {
                break;
            }

            thread::sleep(Duration::from_millis(500));
        }
    });

    // Setting up the terminal
    enable_raw_mode()?; // Turn off line buffering
    stdout().execute(EnterAlternateScreen)?; // Swap to a fresh screen

    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    // Event loop and rendering
    loop {
        if let Ok(latest_metrics) = rx.try_recv() {
            current_metrics = latest_metrics;
        }

        terminal.draw(|frame| render(frame, &current_metrics))?;

        // Keyboard input
        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.code == KeyCode::Char('q')
        {
            break;
        }
    }

    // Cleanup when breaking the loop
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_ratio_stays_in_gauge_range() {
        assert!(usage_ratio(5, 0).abs() < f64::EPSILON);
        assert!((usage_ratio(1, 4) - 0.25).abs() < f64::EPSILON);
        assert!((usage_ratio(8, 4) - 1.0).abs() < f64::EPSILON);
    }
}
