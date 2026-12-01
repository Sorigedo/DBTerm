#!/usr/bin/env python3
"""Compare export newline framing only; no database, app, or saved configuration."""
import json
import pathlib
import subprocess
import tempfile

PROJECT = pathlib.Path(__file__).resolve().parents[2]
MODULE = PROJECT / 'src-tauri/src/commands/db_export/line_buffer.rs'
SOURCE = r'''
use std::hint::black_box;
use std::time::Instant;
#[path = MODULE_PATH]
mod line_buffer;

fn legacy(input: &[u8], chunk: usize) -> (usize, usize) {
    let mut pending = Vec::new();
    let mut result = (0, 0);
    for bytes in input.chunks(chunk) {
        pending.extend_from_slice(bytes);
        while let Some(pos) = pending.iter().position(|byte| *byte == b'\n') {
            let line = pending.drain(..=pos).collect::<Vec<_>>();
            result.0 += 1;
            result.1 += black_box(line).len();
        }
    }
    if !pending.is_empty() { result.0 += 1; result.1 += pending.len(); }
    result
}

fn cursor(input: &[u8], chunk: usize) -> (usize, usize) {
    let mut pending = line_buffer::ExportLineBuffer::default();
    let mut result = (0, 0);
    for bytes in input.chunks(chunk) {
        pending.push(bytes);
        while let Some(line) = pending.next_line() {
            result.0 += 1;
            result.1 += black_box(line).len();
        }
    }
    if !pending.remainder().is_empty() { result.0 += 1; result.1 += pending.remainder().len(); }
    result
}

fn run(name: &str, row: &[u8], rows: usize, chunk: usize) {
    let mut input = row.repeat(rows);
    input.extend_from_slice(b"tail");
    let expected = (rows + 1, input.len());
    let mut old_ms = Vec::new();
    let mut new_ms = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        assert_eq!(black_box(legacy(black_box(&input), chunk)), expected);
        old_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        assert_eq!(black_box(cursor(black_box(&input), chunk)), expected);
        new_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    old_ms.sort_by(f64::total_cmp);
    new_ms.sort_by(f64::total_cmp);
    println!("{{\"case\":\"{name}\",\"bytes\":{},\"rows\":{},\"chunk_bytes\":{chunk},\"legacy_median_ms\":{:.3},\"cursor_median_ms\":{:.3},\"ratio\":{:.2}}}", input.len(), expected.0, old_ms[2], new_ms[2], old_ms[2] / new_ms[2]);
}

fn main() {
    run("short_rows_64k", b"[1,\"value\"]\n", 500_000, 65_536);
    run("short_rows_1m", b"[1,\"value\"]\n", 500_000, 1_048_576);
    let mut long_row = vec![b'x'; 1_048_576];
    long_row.push(b'\n');
    run("long_rows_4k", &long_row, 4, 4096);
}
'''

with tempfile.TemporaryDirectory(prefix='dbterm-export-framing-') as directory:
    root = pathlib.Path(directory)
    source = root / 'bench.rs'
    source.write_text(SOURCE.replace('MODULE_PATH', json.dumps(str(MODULE))))
    binary = root / 'bench'
    subprocess.run(['rustc', '--edition=2021', '-O', str(source), '-o', str(binary)], check=True)
    subprocess.run([str(binary)], check=True)
print(json.dumps({'temporary_directory_removed': not root.exists(), 'database_or_saved_configuration_accessed': False}))
