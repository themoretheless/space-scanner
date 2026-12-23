//! Time what the Rules window does before it can show anything.
//!
//! `cargo run -p space-clean --release --example rules_window_profile`
use space_clean::{rules_present_on_disk, RuleManager};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let manager = RuleManager::load_for_host()?;
    let load = ms(start);
    let start = Instant::now();
    let index = manager.index();
    let host = index.host_positions();
    let present = rules_present_on_disk(host.iter().map(|&at| &manager.pack.rules[at]));
    println!(
        "host_rules={} present={} load_ms={load:.1} present_ms={:.1}",
        host.len(),
        present.len(),
        ms(start)
    );
    let mut ids: Vec<_> = present.into_iter().collect();
    ids.sort();
    println!("present_hash={}", blake3::hash(ids.join("\n").as_bytes()));
    Ok(())
}
