use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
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
    let packing = Instant::now();
    table.compress_names();
    eprintln!("pack_ms={:.3}", packing.elapsed().as_secs_f64() * 1000.0);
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
    let typing = [
        ("r", 32),
        ("re", 32),
        ("rep", 32),
        ("q", 1),
        ("qx", 0),
        ("rez", 0),
    ];
    let mut timings = vec![Vec::new(); 2 + typing.len()];
    for i in 0..=20 {
        let (narrow, narrow_time) = timed(|| table.query(black_box(needle), 32));
        assert_eq!(narrow.len(), 1);
        assert_eq!(table.path(narrow[0].rec, "C:\\"), table.path(known, "C:\\"));
        if i == 0 {
            eprintln!(
                "first_narrow_answer_ms={:.3} first_narrow_latency_ms={:.3}",
                begin.elapsed().as_secs_f64() * 1000.0,
                narrow_time.0,
            );
        }
        let (hits, scoped_time) = timed(|| {
            let mut scan = table.begin_scoped_scan("C:\\", &scope).unwrap();
            let mut hits = Vec::with_capacity(128);
            loop {
                let done = scan.step(&table, "C:\\", &finder, 128, &mut hits).unwrap();
                if done || hits.len() == 128 {
                    break hits;
                }
            }
        });
        assert_eq!(hits.len(), 74);
        assert!(hits.iter().all(|hit| hit.path.starts_with(&scope)));
        if i == 0 {
            let mut scoped_paths: Vec<_> = hits.iter().map(|hit| &hit.path).collect();
            scoped_paths.sort_unstable();
            eprintln!(
                "scoped_paths={} digest={:016x}",
                scoped_paths.len(),
                digest(&scoped_paths)
            );
        }
        if i != 0 {
            timings[0].push(narrow_time);
            timings[1].push(scoped_time);
        }
        for (k, (query, expected)) in typing.into_iter().enumerate() {
            let (paths, elapsed) = timed(|| {
                table
                    .query(black_box(query), 32)
                    .iter()
                    .map(|hit| table.path(hit.rec, "C:\\").unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(paths.len(), expected);
            if i == 0 {
                eprintln!(
                    "answers query={query} total={} digest={:016x}",
                    paths.len(),
                    digest(&paths)
                );
            } else {
                timings[2 + k].push(elapsed);
            }
        }
    }
    for (test, mut samples) in ["narrow", "scoped_first_page"]
        .into_iter()
        .chain(typing.into_iter().map(|(query, _)| query))
        .zip(timings)
    {
        samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let p95 = samples[18].0;
        let (min, max) = (samples[0].0, samples[19].0);
        let p50 = (samples[9].0 + samples[10].0) / 2.0;
        samples.sort_unstable_by_key(|sample| sample.1);
        eprintln!(
            "{test} p50_ms={p50:.3} p95_ms={p95:.3} min_ms={min:.3} max_ms={max:.3} p95_cpu_cycles={}",
            samples[18].1,
        );
    }

    eprintln!(
        "after_queries private_kib={:?} anon_kib={:?} file_pss_kib={:?}",
        private_kib(),
        smaps_kib(&["Anonymous:"]),
        smaps_kib(&["Pss_File:"])
    );
    #[cfg(target_os = "linux")]
    eprintln!("after_queries resident_kib={:?}", smaps_kib(&["Rss:"]));
    #[cfg(windows)]
    if let Some((ws, private_ws, _)) = windows_memory() {
        eprintln!("after_queries working_set_kib={ws} private_working_set_kib={private_ws}");
    }

    if std::env::var_os("EXPLORUST_COMPACTION_BENCH").is_some() {
        benchmark_compaction(table);
        return;
    }

    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("EXPLORUST_SNAPSHOT_BENCH") {
        table.journal_current = false;
        snapshot::reload(table, std::path::Path::new(&path), needle, known);
    }
}

fn benchmark_compaction(mut table: Table) {
    use parking_lot::{RwLock, RwLockWriteGuard};

    const DELETES: u32 = 800_000;
    const RENAMES: u32 = 400_000;
    const RENAMED: &str = "Journal edit ÉTÉ.txt";
    let deleted = || (0..DELETES).map(|n| 140_000 + n * 8);
    let renamed = || (0..RENAMES).map(|n| 140_001 + n * 16);
    let record = |i| 16 + i + i / 27;
    let names = table.len();
    for i in deleted() {
        table.remove(record(i));
    }
    for i in renamed() {
        table.upsert(record(i), ROOT, RENAMED, false, false, 0);
    }
    assert_eq!(table.dead, (DELETES + RENAMES) as usize);

    let table = RwLock::new(table);
    let mut slices = 0;
    let mut peak = 0.0f64;
    let mut peak_slice = 0;
    let mut total = 0.0;
    let (last, retired) = loop {
        let mut names = table.write();
        let start = Instant::now();
        let step = names.compact_pending_slice();
        RwLockWriteGuard::unlock_fair(names);
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        slices += 1;
        total += elapsed;
        if elapsed > peak {
            peak = elapsed;
            peak_slice = slices;
        }
        if !step.more {
            let start = Instant::now();
            drop(step);
            break (elapsed, start.elapsed().as_secs_f64() * 1000.0);
        }
    };

    let table = table.into_inner();
    assert_eq!(table.len(), names - DELETES as usize);
    assert_eq!(table.dead, 0);
    assert_eq!(table.starts.len(), table.len());
    assert!(deleted().all(|i| table.name(record(i)).is_none()));
    assert!(renamed().all(|i| table.name(record(i)).as_deref() == Some(RENAMED)));
    eprintln!(
        "compaction names={names} deletes={DELETES} renames={RENAMES} slices={slices} peak_slice={peak_slice} peak_lock_ms={peak:.3} last_lock_ms={last:.3} total_lock_ms={total:.3} retired_after_unlock_ms={retired:.3} verified_live={}",
        table.len()
    );
}

fn digest<T: Hash>(value: &T) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn timed<T>(call: impl FnOnce() -> T) -> (T, (f64, u64)) {
    let before = process_cycles();
    let start = Instant::now();
    let result = call();
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    (result, (elapsed, process_cycles().saturating_sub(before)))
}

#[cfg(windows)]
fn process_cycles() -> u64 {
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
    let mut cycles = 0;
    // SAFETY: the process handle is current and the counter is writable.
    unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) }.unwrap();
    cycles
}

#[cfg(not(windows))]
fn process_cycles() -> u64 {
    0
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
