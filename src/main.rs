use std::io::Result;
use std::sync::mpsc;
use std::thread;
use sysinfo::System;
use std::time::Duration;
use crossterm::{
    terminal::{enable_raw_mode, disable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use crossterm::event::{self, Event, KeyCode};
use std::io::stdout;
use ratatui::{
    backend::CrosstermBackend, Terminal,
    layout::{Constraint, Direction, Layout},
    style::{Color, Style},
    widgets::{Block, Borders, Gauge},
};

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Default)]
struct SystemMetrics {
    cpu_usage: f32,
    ram_used_bytes: u64,
    ram_total_bytes: u64,
}
fn main() -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut current_metrics = SystemMetrics::default();

    // Background thread
    thread::spawn(move || {
        let mut sys = System::new_all().expect("Failed to initialize system metrics");
        loop {
            sys.refresh_cpu_usage();
            sys.refresh_memory();

            let metrics = SystemMetrics {
                cpu_usage: sys.global_cpu_usage(),
                ram_used_bytes: sys.used_memory(),
                ram_total_bytes: sys.total_memory(),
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

        terminal.draw(|f| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(50), // Top half for CPU
                    Constraint::Percentage(50), // Bottom half for RAM
                ])
                .split(f.area());

            let cpu_gauge = Gauge::default()
                .block(Block::default().title(" CPU Usage ").borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Green))
                .percent(current_metrics.cpu_usage as u16);

            let ram_used_gib = current_metrics.ram_used_bytes as f64 / BYTES_PER_GIB;
            let ram_total_gib = current_metrics.ram_total_bytes as f64 / BYTES_PER_GIB;
            // Total is 0 until the first metrics arrive; avoid NaN in the ratio.
            let mut ram_ratio = 0.0;
            if ram_total_gib > 0.0 {
                ram_ratio = ram_used_gib / ram_total_gib;
            }
            let ram_label = format!("{ram_used_gib:.1} / {ram_total_gib:.1} GiB");

            let ram_gauge = Gauge::default()
                .block(Block::default().title(" RAM Usage ").borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Cyan))
                .ratio(ram_ratio)
                .label(ram_label);

            // 4. Render widgets into their specific chunks
            f.render_widget(cpu_gauge, chunks[0]);
            f.render_widget(ram_gauge, chunks[1]);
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