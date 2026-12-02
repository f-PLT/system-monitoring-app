use crossterm::event::{self, Event, KeyCode};
use crossterm::{
    ExecutableCommand,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use nvml_wrapper::Nvml;
use ratatui::{
    Terminal,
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

        terminal.draw(|frame| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(50), // Top half for CPU
                    Constraint::Percentage(50), // Bottom half for RAM
                    Constraint::Percentage(25), // GPU Util
                    Constraint::Percentage(25), // GPU Mem
                ])
                .split(frame.area());

            // # CPU
            let cpu_gauge = Gauge::default()
                .block(Block::default().title(" CPU Usage ").borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Green))
                .percent(current_metrics.cpu_usage as u16);

            // # RAM
            let ram_used_gib = current_metrics.ram_used_bytes as f64 / BYTES_PER_GIB;
            let ram_total_gib = current_metrics.ram_total_bytes as f64 / BYTES_PER_GIB;
            let ram_mem_pct = (current_metrics.ram_used_bytes as f64
                / current_metrics.ram_total_bytes as f64)
                * 100.0;
            // Total is 0 until the first metrics arrive; avoid NaN in the ratio.
            let mut ram_ratio = 0.0;
            if ram_total_gib > 0.0 {
                ram_ratio = ram_used_gib / ram_total_gib;
            }
            let ram_label = format!(" RAM Usage ({ram_used_gib:.1} / {ram_total_gib:.1} GiB) ");

            let ram_gauge = Gauge::default()
                .block(Block::default().title(ram_label).borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Cyan))
                .percent(ram_mem_pct as u16);
            // # GPU
            let gpu = Gauge::default()
                .block(
                    Block::default()
                        .title(" GPU Processor ")
                        .borders(Borders::ALL),
                )
                .gauge_style(Style::default().fg(Color::Magenta))
                .percent(current_metrics.gpu_usage as u16);
            let gpu_mem_pct = ((current_metrics.gpu_mem_used as f64
                / current_metrics.gpu_mem_total as f64)
                * 100.0) as u16;
            let gpu_mem_title = format!(
                " GPU Memory ({}/{} MB) ",
                current_metrics.gpu_mem_used  / BYTES_PER_MIB as u64,
                current_metrics.gpu_mem_total / BYTES_PER_MIB as u64
            );
            let gpu_mem = Gauge::default()
                .block(Block::default().title(gpu_mem_title).borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Red))
                .percent(gpu_mem_pct);

            // 4. Render widgets into their specific chunks
            frame.render_widget(cpu_gauge, chunks[0]);
            frame.render_widget(ram_gauge, chunks[1]);
            frame.render_widget(gpu, chunks[2]);
            frame.render_widget(gpu_mem, chunks[3]);
        })?;

        // Keyboard input
        if event::poll(Duration::from_millis(50))? {
            if let Event::Key(key) = event::read()? {
                if key.code == KeyCode::Char('q') {
                    break;
                }
            }
        }
    }

    // Cleanup when breaking the loop
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    Ok(())
}
