//! Time each phase of a junk scan with the real catalog and the current `HOME`.
//!
//! `cargo run -p space-clean --release --example phase_profile -- [runs] [report.json]`
//!
//! Point `HOME` at a fixture to compare builds: the optional JSON report holds
//! every finding, so two versions can be checked for identical results.
use space_clean::{
    load_scan_set, rules_present_on_disk, scan_rules, Rule, RuleManager, RulePrefs, ScanOptions,
};
use std::time::Instant;

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let runs: usize = args.next().map_or(Ok(5), |n| n.parse())?;
    let output = args.next();
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;

    // `PHASE_CATALOG=1` loads the whole catalog, as the Rules window does.
    let start = Instant::now();
    let rules: Vec<Rule> = if std::env::var_os("PHASE_CATALOG").is_some() {
        let manager = RuleManager::load_default()?;
        manager.scan_rules(&[]).into_iter().cloned().collect()
    } else {
        let dirs = space_clean::default_rules_dirs();
        let mut prefs = RulePrefs::load();
        prefs.migrate_catalog_aliases(&dirs)?;
        load_scan_set(&dirs, &prefs)?
    };
    let load = ms(start);

    let (mut roots, mut scans, mut last) = (Vec::new(), Vec::new(), None);
    let mut present = 0;
    // The first pass warms the file cache and is not counted.
    for run in 0..=runs.max(1) {
        let start = Instant::now();
        present = rules_present_on_disk(&rules).len();
        let root_time = ms(start);
        let start = Instant::now();
        let report = scan_rules(&rules, &ScanOptions::default())?;
        let scan_time = ms(start);
        if run == 0 {
            println!("first pass: roots_ms={root_time:.1} scan_ms={scan_time:.1}");
        } else {
            roots.push(root_time);
            scans.push(scan_time);
        }
        last = Some(report);
    }
    let report = last.expect("at least one run");
    println!(
        "rules={} present={present} findings={} bytes={}",
        rules.len(),
        report.findings.len(),
        report.total_bytes
    );
    println!(
        "load_ms={load:.1} roots_ms={:.1} scan_ms={:.1}",
        median(roots),
        median(scans)
    );
    if let Some(path) = output {
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
    }
    Ok(())
}
