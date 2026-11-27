use super::*;
use std::hint::black_box;
use std::time::Instant;

#[cfg(target_os = "linux")]
mod snapshot;

// cargo test --release -p fsindex --lib seven_million_names -- --ignored --nocapture
#[test]
#[ignore = "release benchmark with 7 million names"]
fn seven_million_names() {
    let count = 7_000_000u32;
    let mut table = Table::new();
    let begin = Instant::now();
    table.upsert(ROOT, ROOT, ".", true, false, 0);
    for i in 0..count - 2 {
        let (rec, parent, name, dir) = synthetic_name(i);
        // Unhydrated files retain zero. The rest span several years at FILETIME precision.
        let modified = if dir || i % 13 == 0 {
            0
        } else {
            133_138_374_000_000_000 + i64::from(i) * 234_567_891
        };
        table.upsert(rec, parent, &name, dir, i % 91 == 0, modified);
    }
    let needle = "uniquenarrowneedle";
    let known = 16 + count + count / 27;
    table.upsert(known, ROOT, &format!("human-{needle}.txt"), false, false, 0);
    let built = begin.elapsed();
    table.settle();
    table.shrink();
    #[cfg(target_os = "linux")]
    if std::env::var_os("EXPLORUST_RECONCILE_BENCH").is_some() {
        snapshot::reconcile_names(table, count, known, needle);
        return;
    }
    if let Some(path) = std::env::var_os("EXPLORUST_ARENA_BENCH") {
        let clock = Instant::now();
        table.back_arenas(std::path::Path::new(&path)).unwrap();
        eprintln!(
            "map_ms={:.3} mapped_bytes={}",
            clock.elapsed().as_secs_f64() * 1000.0,
            table.mapped_bytes()
        );
    }
    benchmark_queries(table, begin, built, count, known, needle);
}

fn synthetic_name(i: u32) -> (u32, u32, String, bool) {
    let vocabulary = [
        "report",
        "setup",
        "image",
        "Microsoft",
        "config",
        "data",
        "readme",
        "photo",
        "build",
        "notes",
        "Été",
        "Documents",
        "node_modules",
        "videos",
        "work",
        "packed",
    ];
    let extensions = ["txt", "dll", "png", "json", "exe", "md", "rs", "mp4"];
    let rec = 16 + i + i / 27;
    let word = vocabulary[i as usize % vocabulary.len()];
    let dir = i < 140_000;
    let parent = if i < 32 {
        ROOT
    } else if dir {
        16 + i / 9 + i / 9 / 27
    } else {
        let folder = (i.wrapping_mul(18371) % 139_968) + 32;
        16 + folder + folder / 27
    };
    let name = if dir {
        format!("{word} folder {i}")
    } else {
        let suffix = vocabulary[(i >> 9) as usize % vocabulary.len()];
        let ext = extensions[((i >> 5) ^ i) as usize % extensions.len()];
        format!("{word}_{suffix}-{i}.{ext}")
    };
    (rec, parent, name, dir)
}

fn benchmark_queries(
    mut table: Table,
    begin: Instant,
    built: std::time::Duration,
    count: u32,
    known: u32,
    needle: &str,
) {
    table.journal_current = true;
    table.finish_initial_links();
    assert_eq!(table.len(), count as usize);
    eprintln!(
        "build_ms={:.3} ready_ms={:.3} names={} arena_bytes={:?} private_kib={:?} anon_kib={:?} file_pss_kib={:?}",
        built.as_secs_f64() * 1000.0,
        begin.elapsed().as_secs_f64() * 1000.0,
        table.len(),
        table.arena_bytes(),
        private_kib(),
        smaps_kib(&["Anonymous:"]),
        smaps_kib(&["Pss_File:"]),
    );

    let scope = table.path(16 + 3_521 + 3_521 / 27, "C:\\").unwrap();
    let finder = memmem::Finder::new(b"report");
    let mut timings = [Vec::new(), Vec::new(), Vec::new()];
    for i in 0..=20 {
        let start = Instant::now();
        let narrow = table.query(black_box(needle), 32);
        let narrow_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(narrow.len(), 1);
        assert_eq!(table.path(narrow[0].rec, "C:\\"), table.path(known, "C:\\"));
        if i == 0 {
            eprintln!(
                "first_narrow_answer_ms={:.3}",
                begin.elapsed().as_secs_f64() * 1000.0
            );
        }
        let start = Instant::now();
        let broad = table.query(black_box("r"), 32);
        let paths = broad
            .iter()
            .filter_map(|hit| table.path(hit.rec, "C:\\"))
            .collect::<Vec<_>>();
        let broad_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(paths.len(), 32);
        let start = Instant::now();
        let mut scan = table.begin_scoped_scan("C:\\", &scope).unwrap();
        let mut hits = Vec::with_capacity(128);
        loop {
            let done = scan.step(&table, "C:\\", &finder, 128, &mut hits).unwrap();
            if done || hits.len() == 128 {
                break;
            }
        }
        let scoped_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert!(!hits.is_empty() && hits.iter().all(|hit| hit.path.starts_with(&scope)));
        if i != 0 {
            for (samples, ms) in timings.iter_mut().zip([narrow_ms, broad_ms, scoped_ms]) {
                samples.push(ms);
            }
        }
        if i == 0 {
            eprintln!(
                "answers narrow={} broad={} scoped={} broad_first={} scope={scope}",
                narrow.len(),
                broad.len(),
                hits.len(),
                paths[0]
            );
        }
    }
    for (test, mut samples) in ["narrow", "broad", "scoped_first_page"]
        .into_iter()
        .zip(timings)
    {
        samples.sort_unstable_by(f64::total_cmp);
        eprintln!(
            "{test} p50_ms={:.3} p95_ms={:.3} min_ms={:.3} max_ms={:.3}",
            (samples[9] + samples[10]) / 2.0,
            samples[18],
            samples[0],
            samples[19]
        );
    }

    eprintln!(
        "after_queries private_kib={:?} anon_kib={:?} file_pss_kib={:?}",
        private_kib(),
        smaps_kib(&["Anonymous:"]),
        smaps_kib(&["Pss_File:"])
    );
    #[cfg(windows)]
    if let Some((ws, private_ws, _)) = windows_memory() {
        eprintln!("after_queries working_set_kib={ws} private_working_set_kib={private_ws}");
    }

    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("EXPLORUST_SNAPSHOT_BENCH") {
        table.journal_current = false;
        snapshot::reload(table, std::path::Path::new(&path), needle, known);
    }
}

#[cfg(not(windows))]
fn private_kib() -> Option<usize> {
    smaps_kib(&["Private_Clean:", "Private_Dirty:"])
}

#[cfg(windows)]
fn private_kib() -> Option<usize> {
    windows_memory().map(|(_, _, private)| private)
}

#[cfg(windows)]
fn windows_memory() -> Option<(usize, usize, usize)> {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb,
        ..Default::default()
    };
    // SAFETY: the output structure is writable and `cb` is its actual size.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            cb,
        )
    }
    .ok()?;
    Some((
        counters.WorkingSetSize / 1024,
        counters.PrivateWorkingSetSize / 1024,
        counters.PrivateUsage / 1024,
    ))
}

fn smaps_kib(keys: &[&str]) -> Option<usize> {
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    keys.iter()
        .map(|key| {
            smaps.lines().find_map(|line| {
                line.strip_prefix(key)?
                    .split_whitespace()
                    .next()?
                    .parse::<usize>()
                    .ok()
            })
        })
        .sum()
}
