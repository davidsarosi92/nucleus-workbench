// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A result of any size under a fixed memory budget.
//!
//! Batches stay in memory until the budget is reached; the least recently
//! used then go to a spill file. The UI reads windows of rows with
//! [`ResultSet::window`], which never touches the disk: what is not in
//! memory is reported missing and loaded by the result's own thread.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};

use arrow_array::RecordBatch;
use arrow_ipc::reader::StreamReader;
use arrow_ipc::writer::StreamWriter;
use arrow_schema::SchemaRef;

use crate::format;

/// The longest text a grid cell carries; the whole value is asked for apart.
pub const CELL_LIMIT: usize = 256;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A column as the UI shows it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ColumnInfo {
    pub name: String,
    /// The database's own name for the type.
    pub type_name: String,
    /// Whether values align right.
    pub numeric: bool,
}

struct Slot {
    start: u64,
    rows: usize,
    bytes: usize,
    memory: Option<RecordBatch>,
    /// Offset and length in the spill file.
    disk: Option<(u64, usize)>,
    used: u64,
}

#[derive(Default)]
struct Inner {
    slots: Vec<Slot>,
    rows: u64,
    memory: usize,
    clock: u64,
    wanted: BTreeSet<usize>,
    /// Why the spill file could not be read or written, if so.
    problem: Option<String>,
}

struct Spill {
    file: File,
    path: PathBuf,
    end: u64,
}

impl Drop for Spill {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What a result takes, for the status bar.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Usage {
    pub rows: u64,
    pub memory: usize,
    pub disk: u64,
    pub problem: Option<String>,
}

pub struct ResultSet {
    pub schema: SchemaRef,
    pub columns: Vec<ColumnInfo>,
    budget: usize,
    spill_path: PathBuf,
    inner: Mutex<Inner>,
    /// Never locked by the UI's thread.
    spill: Mutex<Option<Spill>>,
    wake: Arc<(Mutex<bool>, Condvar)>,
}

impl ResultSet {
    pub fn new(
        schema: SchemaRef,
        columns: Vec<ColumnInfo>,
        budget: usize,
        spill_path: PathBuf,
    ) -> Arc<Self> {
        let set = Arc::new(Self {
            schema,
            columns,
            budget,
            spill_path,
            inner: Mutex::default(),
            spill: Mutex::new(None),
            wake: Arc::default(),
        });
        let (weak, wake) = (Arc::downgrade(&set), Arc::clone(&set.wake));
        std::thread::Builder::new()
            .name("wb-pages".into())
            .spawn(move || Self::load_wanted(weak, wake))
            .expect("a thread starts");
        set
    }

    /// Adds a batch, spilling older ones past the budget. The caller's
    /// thread does the writing.
    pub fn push(&self, batch: RecordBatch) -> io::Result<()> {
        if batch.num_rows() == 0 {
            return Ok(());
        }
        {
            let mut i = lock(&self.inner);
            i.clock += 1;
            let bytes = batch.get_array_memory_size();
            let slot = Slot {
                start: i.rows,
                rows: batch.num_rows(),
                bytes,
                memory: Some(batch),
                disk: None,
                used: i.clock,
            };
            i.rows += slot.rows as u64;
            i.memory += bytes;
            i.slots.push(slot);
        }
        self.shrink()
    }

    /// Evicts least recently used batches until the budget holds.
    fn shrink(&self) -> io::Result<()> {
        loop {
            let (at, batch) = {
                let mut i = lock(&self.inner);
                if i.memory <= self.budget {
                    return Ok(());
                }
                let mut held = i
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.memory.is_some());
                let Some((at, _)) = held.by_ref().min_by_key(|(_, s)| s.used) else {
                    return Ok(());
                };
                if i.slots.iter().filter(|s| s.memory.is_some()).count() == 1 {
                    return Ok(()); // one batch larger than the budget
                }
                if i.slots[at].disk.is_some() {
                    i.slots[at].memory = None;
                    i.memory -= i.slots[at].bytes;
                    continue;
                }
                (at, i.slots[at].memory.clone().expect("held"))
            };
            // Written without the index locked: the UI goes on reading.
            let place = self.write(&batch)?;
            let mut i = lock(&self.inner);
            i.slots[at].disk = Some(place);
            if i.slots[at].memory.take().is_some() {
                i.memory -= i.slots[at].bytes;
            }
        }
    }

    fn write(&self, batch: &RecordBatch) -> io::Result<(u64, usize)> {
        let mut bytes = Vec::with_capacity(batch.get_array_memory_size() + 1024);
        let mut w = StreamWriter::try_new(&mut bytes, &self.schema).map_err(io::Error::other)?;
        w.write(batch).map_err(io::Error::other)?;
        w.finish().map_err(io::Error::other)?;
        drop(w);
        let mut spill = lock(&self.spill);
        if spill.is_none() {
            let mut o = File::options();
            o.read(true).write(true).create_new(true);
            // Results may hold personal data: readable by this user alone.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            *spill = Some(Spill {
                file: o.open(&self.spill_path)?,
                path: self.spill_path.clone(),
                end: 0,
            });
        }
        let s = spill.as_mut().expect("just made");
        s.file.seek(SeekFrom::Start(s.end))?;
        s.file.write_all(&bytes)?;
        let at = s.end;
        s.end += bytes.len() as u64;
        Ok((at, bytes.len()))
    }

    fn read(&self, (at, len): (u64, usize)) -> io::Result<RecordBatch> {
        let mut bytes = vec![0; len];
        {
            let mut spill = lock(&self.spill);
            let s = spill
                .as_mut()
                .ok_or_else(|| io::Error::other("no spill file"))?;
            s.file.seek(SeekFrom::Start(at))?;
            s.file.read_exact(&mut bytes)?;
        }
        StreamReader::try_new(&bytes[..], None)
            .map_err(io::Error::other)?
            .next()
            .ok_or_else(|| io::Error::other("an empty page"))?
            .map_err(io::Error::other)
    }

    /// The batch `at`, from memory or the disk: for exports and local work,
    /// not for the UI's thread.
    pub fn batch(&self, at: usize) -> io::Result<Option<RecordBatch>> {
        let place = {
            let mut i = lock(&self.inner);
            i.clock += 1;
            let clock = i.clock;
            let Some(s) = i.slots.get_mut(at) else {
                return Ok(None);
            };
            if let Some(b) = &s.memory {
                let b = b.clone();
                s.used = clock;
                return Ok(Some(b));
            }
            s.disk.expect("a batch is in memory or on disk")
        };
        self.read(place).map(Some)
    }

    fn load_wanted(set: Weak<Self>, wake: Arc<(Mutex<bool>, Condvar)>) {
        loop {
            {
                let mut ready = lock(&wake.0);
                while !*ready {
                    ready = wake.1.wait(ready).unwrap_or_else(|e| e.into_inner());
                }
                *ready = false;
            }
            loop {
                let Some(set) = set.upgrade() else { return };
                // The newest wish first: a fast scroll leaves the others behind.
                let next = {
                    let mut i = lock(&set.inner);
                    let next = i.wanted.pop_last();
                    next.and_then(|at| i.slots[at].disk.map(|d| (at, d)))
                };
                let Some((at, place)) = next else { break };
                let read = set.read(place);
                {
                    let mut i = lock(&set.inner);
                    match read {
                        Ok(b) => {
                            i.clock += 1;
                            let clock = i.clock;
                            let s = &mut i.slots[at];
                            s.used = clock;
                            let bytes = s.bytes;
                            if s.memory.replace(b).is_none() {
                                i.memory += bytes;
                            }
                        }
                        Err(e) => i.problem = Some(format!("reading the result's file: {e}")),
                    }
                }
                if let Err(e) = set.shrink() {
                    lock(&set.inner).problem = Some(format!("writing the result's file: {e}"));
                }
            }
        }
    }

    pub fn usage(&self) -> Usage {
        // `spill` may be held through a write: its size is taken from the slots.
        let i = lock(&self.inner);
        Usage {
            rows: i.rows,
            memory: i.memory,
            disk: i
                .slots
                .iter()
                .filter_map(|s| s.disk)
                .map(|d| d.1 as u64)
                .sum(),
            problem: i.problem.clone(),
        }
    }

    /// Rows `first..first + count` of the columns given, as text for the
    /// grid; never waits for the disk. Little-endian: `u32` rows, `u32`
    /// columns, a flag per cell (row by row: 1 NULL, 2 cut short, 4 not
    /// loaded yet), zeros up to a multiple of 4, `u32` offsets (cells + 1),
    /// UTF-8.
    pub fn window(&self, first: u64, count: usize, columns: &[usize]) -> Vec<u8> {
        let mut parts: Vec<(Option<RecordBatch>, usize, usize)> = Vec::new();
        let mut rows = 0;
        {
            let mut i = lock(&self.inner);
            i.clock += 1;
            let clock = i.clock;
            let end = first.saturating_add(count as u64).min(i.rows);
            let mut at = i
                .slots
                .partition_point(|s| s.start + s.rows as u64 <= first);
            let mut row = first;
            let mut missing = BTreeSet::new();
            while row < end {
                let s = &mut i.slots[at];
                s.used = clock;
                let from = (row - s.start) as usize;
                let n = (s.rows - from).min((end - row) as usize);
                if s.memory.is_none() {
                    missing.insert(at);
                }
                parts.push((s.memory.clone(), from, n));
                rows += n;
                row += n as u64;
                at += 1;
            }
            // Wishes of windows scrolled past are dropped.
            i.wanted = missing;
            if !i.wanted.is_empty() {
                drop(i);
                *lock(&self.wake.0) = true;
                self.wake.1.notify_one();
            }
        }
        let cells = rows * columns.len();
        let mut flags = Vec::with_capacity(cells);
        let mut offsets: Vec<u32> = Vec::with_capacity(cells + 1);
        let mut text = String::with_capacity(cells * 12);
        offsets.push(0);
        for (batch, from, n) in &parts {
            for r in *from..from + n {
                for &c in columns {
                    let start = text.len();
                    flags.push(match batch {
                        None => 4,
                        Some(b) if c >= b.num_columns() || b.column(c).is_null(r) => 1,
                        Some(b) => {
                            u8::from(format::cell(&mut text, b.column(c), r, CELL_LIMIT)) * 2
                        }
                    });
                    debug_assert!(text.len() >= start);
                    offsets.push(text.len() as u32);
                }
            }
        }
        let mut out = Vec::with_capacity(12 + cells * 5 + text.len());
        out.extend((rows as u32).to_le_bytes());
        out.extend((columns.len() as u32).to_le_bytes());
        out.extend(&flags);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(offsets.iter().flat_map(|o| o.to_le_bytes()));
        out.extend(text.as_bytes());
        out
    }

    /// One value whole (`None`: NULL or no such cell). May read the disk.
    pub fn value(&self, row: u64, column: usize) -> io::Result<Option<String>> {
        let (at, start) = {
            let i = lock(&self.inner);
            let at = i.slots.partition_point(|s| s.start + s.rows as u64 <= row);
            match i.slots.get(at) {
                Some(s) => (at, s.start),
                None => return Ok(None),
            }
        };
        let Some(b) = self.batch(at)? else {
            return Ok(None);
        };
        let r = (row - start) as usize;
        if column >= b.num_columns() || b.column(column).is_null(r) {
            return Ok(None);
        }
        let mut s = String::new();
        format::cell(&mut s, b.column(column), r, usize::MAX);
        Ok(Some(s))
    }
}

impl Drop for ResultSet {
    fn drop(&mut self) {
        // The pages' thread sees the set gone and ends.
        *lock(&self.wake.0) = true;
        self.wake.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Int64Array, StringArray};
    use arrow_schema::{DataType, Field, Schema};

    fn set(budget: usize, name: &str) -> Arc<ResultSet> {
        let schema = Arc::new(Schema::new(vec![
            Field::new("id", DataType::Int64, true),
            Field::new("t", DataType::Utf8, true),
        ]));
        let info = |n: &str| ColumnInfo {
            name: n.into(),
            type_name: String::new(),
            numeric: false,
        };
        let path = std::env::temp_dir().join(format!("wb-test-{}-{name}", std::process::id()));
        ResultSet::new(schema, vec![info("id"), info("t")], budget, path)
    }

    fn fill(s: &ResultSet, batches: i64) {
        for b in 0..batches {
            let ids =
                Int64Array::from_iter((0..1000).map(|i| (i % 10 != 3).then_some(b * 1000 + i)));
            let t = StringArray::from_iter_values((0..1000).map(|i| format!("é{}", b * 1000 + i)));
            s.push(
                RecordBatch::try_new(s.schema.clone(), vec![Arc::new(ids), Arc::new(t)]).unwrap(),
            )
            .unwrap();
        }
    }

    fn cells(w: &[u8]) -> Vec<(u8, String)> {
        let u = |at: usize| u32::from_le_bytes(w[at..at + 4].try_into().unwrap()) as usize;
        let n = u(0) * u(4);
        let off = 8 + n.next_multiple_of(4);
        let text = off + (n + 1) * 4;
        (0..n)
            .map(|i| {
                let t = &w[text + u(off + i * 4)..text + u(off + i * 4 + 4)];
                (w[8 + i], String::from_utf8(t.to_vec()).unwrap())
            })
            .collect()
    }

    #[test]
    fn a_window_crosses_batches() {
        let s = set(usize::MAX, "cross");
        fill(&s, 3);
        let c = cells(&s.window(999, 2, &[0, 1]));
        assert_eq!(
            c,
            [
                (0, "999".into()),
                (0, "é999".into()),
                (0, "1000".into()),
                (0, "é1000".into())
            ]
        );
        assert_eq!(cells(&s.window(3, 1, &[0]))[0].0, 1, "NULL");
        assert!(cells(&s.window(3000, 10, &[0])).is_empty());
    }

    #[test]
    fn the_budget_holds_and_spilled_rows_come_back() {
        let s = set(200_000, "budget");
        fill(&s, 100);
        let u = s.usage();
        assert_eq!(u.rows, 100_000);
        assert!(u.memory <= 200_000, "{u:?}");
        assert!(u.disk > 0);
        let path = s.spill_path.clone();
        assert!(path.exists());
        assert_eq!(cells(&s.window(5, 1, &[1]))[0].0, 4, "not loaded yet");
        let from = std::time::Instant::now();
        let got = loop {
            let c = cells(&s.window(5, 1, &[1])).remove(0);
            if c.0 != 4 {
                break c;
            }
            assert!(from.elapsed().as_secs() < 5, "never loaded");
            std::thread::yield_now();
        };
        assert_eq!(got, (0, "é5".into()));
        assert_eq!(s.value(50_001, 1).unwrap().unwrap(), "é50001");
        assert!(s.usage().problem.is_none());
        drop(s);
        // The pages' thread may hold the last reference for a moment.
        let from = std::time::Instant::now();
        while path.exists() {
            assert!(from.elapsed().as_secs() < 5, "the spill file stays");
            std::thread::yield_now();
        }
    }
}
