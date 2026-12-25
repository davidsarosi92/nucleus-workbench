// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Connections, each on a thread of its own, and the statements they run.
//!
//! Nothing here makes a caller wait: work is queued and its state read.
//! Every state says when the other side last gave a sign of life, so the
//! status bar can name what is stuck, where and since when; and a stuck
//! connection can always be left behind ([`Conn::abandon`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use serde::Serialize;

use crate::driver::*;
use crate::store::{ColumnInfo, ResultSet, Usage, lock};

/// Without a sign of life for this long a piece of work counts as stalled.
pub const STALLED_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Behind another statement of its connection.
    Queued,
    /// Sent; no row yet.
    Waiting,
    /// Rows are coming.
    Receiving,
    /// Kept up to date until stopped.
    Live,
    Done,
    Failed,
    Cancelled,
}

impl Phase {
    pub fn over(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

struct RunState {
    phase: Phase,
    command: String,
    count: u64,
    error: Option<Failure>,
    started: Option<Instant>,
    first_row_ms: Option<u64>,
    elapsed_us: Option<u64>,
    truncated: bool,
    /// Grows when a live result changed; what came and went then.
    changes: (u64, u64, u64),
}

/// One statement and its result.
pub struct Run {
    pub sql: String,
    /// Rows to keep (0: all).
    limit: u64,
    live: bool,
    /// A live run's is replaced at each change.
    result: Mutex<Option<Arc<ResultSet>>>,
    state: Mutex<RunState>,
    cancel: AtomicBool,
    born: Instant,
    /// The last sign of life, in milliseconds since `born`.
    beat: AtomicU64,
}

#[derive(Debug, Serialize)]
pub struct RunStatus {
    pub phase: Phase,
    pub command: String,
    pub count: u64,
    pub error: Option<Failure>,
    pub first_row_ms: Option<u64>,
    pub elapsed_ms: u64,
    pub elapsed_us: u64,
    /// Since the last sign of life.
    pub silent_ms: u64,
    pub stalled: bool,
    pub cancelling: bool,
    /// Stopped at the row limit.
    pub truncated: bool,
    /// How often a live result changed; rows that came and went then.
    pub changes: (u64, u64, u64),
    pub usage: Option<Usage>,
}

impl Run {
    fn new(sql: String, limit: u64, live: bool) -> Self {
        Self {
            sql,
            limit,
            live,
            result: Mutex::new(None),
            state: Mutex::new(RunState {
                phase: Phase::Queued,
                command: String::new(),
                count: 0,
                error: None,
                started: None,
                first_row_ms: None,
                elapsed_us: None,
                truncated: false,
                changes: (0, 0, 0),
            }),
            cancel: AtomicBool::new(false),
            born: Instant::now(),
            beat: AtomicU64::new(0),
        }
    }

    fn sign(&self) {
        self.beat.store(self.born.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn result(&self) -> Option<Arc<ResultSet>> {
        lock(&self.result).clone()
    }

    pub fn status(&self) -> RunStatus {
        let s = lock(&self.state);
        let silent =
            (self.born.elapsed().as_millis() as u64).saturating_sub(self.beat.load(Ordering::Relaxed));
        let elapsed_us =
            s.elapsed_us.unwrap_or_else(|| s.started.map_or(0, |t| t.elapsed().as_micros() as u64));
        let working = matches!(s.phase, Phase::Waiting | Phase::Receiving | Phase::Live);
        RunStatus {
            phase: s.phase,
            command: s.command.clone(),
            count: s.count,
            error: s.error.clone(),
            first_row_ms: s.first_row_ms,
            elapsed_ms: elapsed_us / 1000,
            elapsed_us,
            silent_ms: if working { silent } else { 0 },
            stalled: working && silent > STALLED_MS,
            cancelling: self.cancel.load(Ordering::Relaxed) && !s.phase.over(),
            truncated: s.truncated,
            changes: s.changes,
            usage: self.result().map(|r| r.usage()),
        }
    }

    /// Takes a live result's news.
    fn follow(&self, news: Option<Changed>, budget: usize, spill: &std::path::Path) -> Flow {
        self.sign();
        if let Some(n) = news {
            let set = ResultSet::new(n.rows.schema(), n.columns, budget, spill.to_path_buf());
            // Within memory: a live result is small.
            let _ = set.push(n.rows);
            *lock(&self.result) = Some(set);
            let mut s = lock(&self.state);
            s.changes = (s.changes.0 + 1, n.came, n.went);
            if s.phase == Phase::Waiting {
                s.phase = Phase::Live;
                s.first_row_ms = s.started.map(|t| t.elapsed().as_millis() as u64);
            }
        }
        if self.cancel.load(Ordering::Relaxed) { Flow::Stop } else { Flow::More }
    }

    /// Ends the run, unless it has ended already.
    fn finish(&self, phase: Phase, done: Done, error: Option<Failure>) {
        let mut s = lock(&self.state);
        if s.phase.over() {
            return;
        }
        s.phase = phase;
        s.command = done.command;
        s.count = done.count;
        s.error = error;
        s.elapsed_us = Some(s.started.map_or(0, |t| t.elapsed().as_micros() as u64));
    }
}

/// Puts a statement's rows into its run.
struct Keeper<'a> {
    run: &'a Run,
    budget: usize,
    spill: PathBuf,
}

impl Sink for Keeper<'_> {
    fn columns(&mut self, schema: SchemaRef, columns: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.run.sign();
        let set = ResultSet::new(schema, columns, self.budget, self.spill.clone());
        match lock(&self.run.result).replace(set) {
            None => Ok(()),
            Some(_) => Err(Failure::new("a statement gave two results")),
        }
    }

    fn batch(&mut self, mut batch: RecordBatch) -> Result<Flow, Failure> {
        self.run.sign();
        let set = self.run.result().ok_or_else(|| Failure::new("rows before columns"))?;
        let had = set.usage().rows;
        let mut full = false;
        if self.run.limit > 0 && had + batch.num_rows() as u64 >= self.run.limit {
            full = true;
            let keep = (self.run.limit - had) as usize;
            let mut s = lock(&self.run.state);
            // Exactly the limit may be the whole result: said as "at least".
            s.truncated = true;
            batch = batch.slice(0, keep);
        }
        set.push(batch).map_err(|e| Failure::new(format!("keeping the result: {e}")))?;
        let mut s = lock(&self.run.state);
        if s.phase.over() {
            return Ok(Flow::Stop); // abandoned
        }
        if s.phase == Phase::Waiting {
            s.phase = Phase::Receiving;
            s.first_row_ms = s.started.map(|t| t.elapsed().as_millis() as u64);
        }
        drop(s);
        self.run.sign();
        Ok(if full || self.run.cancel.load(Ordering::Relaxed) { Flow::Stop } else { Flow::More })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// Not connected before it is asked to be, or a statement is run.
    Asleep,
    Connecting,
    Ready,
    Busy,
    /// Gone; the next statement connects anew.
    Lost,
    Closed,
}

/// How long what runs may take to stop when its connection is left.
const LEAVE: Duration = Duration::from_millis(1500);

struct ConnState {
    link: Link,
    since: Instant,
    /// What it does now, for the status bar.
    doing: &'static str,
    error: Option<Failure>,
    txn: Txn,
    server: String,
    caps: Caps,
    catalog: Arc<Catalog>,
    catalog_version: u64,
    /// How often it was asked to be read anew, and how many of these are over.
    asked: u64,
    refreshed: u64,
    running: Option<Arc<Run>>,
    /// The session is in a statement, whoever still waits for it.
    inside: bool,
    canceller: Option<Aim>,
    breaker: Option<Signal>,
    /// Its session is closed, if there was one, and its thread over.
    gone: bool,
}

#[derive(Debug, Serialize)]
pub struct ConnStatus {
    pub link: Link,
    pub doing: &'static str,
    /// In this state for.
    pub for_ms: u64,
    pub stalled: bool,
    pub error: Option<Failure>,
    pub txn: Txn,
    pub server: String,
    pub caps: Caps,
    /// Grows when the catalog was read anew.
    pub catalog_version: u64,
    /// Which [`Conn::refresh`] is over, by its number.
    pub refreshed: u64,
}

enum Order {
    Run(Arc<Run>),
    Catalog,
    Schema(String),
    Leave,
}

/// Where results may put what memory does not hold, and how much it may.
#[derive(Clone, Debug)]
pub struct Limits {
    pub spill: PathBuf,
    pub memory: usize,
}

pub struct Conn {
    orders: Sender<Order>,
    state: Arc<Mutex<ConnState>>,
}

/// Opens a session: called on the connection's own thread.
pub type Opener = Box<dyn Fn() -> Result<Box<dyn Session>, Failure> + Send>;

impl Conn {
    pub fn open(opener: Opener, limits: Limits) -> Self {
        Self::new(opener, limits, Link::Connecting)
    }

    /// Connects when it is first needed: at a statement or a refresh.
    pub fn later(opener: Opener, limits: Limits) -> Self {
        Self::new(opener, limits, Link::Asleep)
    }

    fn new(opener: Opener, limits: Limits, link: Link) -> Self {
        let (orders, inbox) = channel();
        let state = Arc::new(Mutex::new(ConnState {
            link,
            since: Instant::now(),
            doing: if link == Link::Connecting { "connecting" } else { "" },
            error: None,
            txn: Txn::Idle,
            server: String::new(),
            caps: Caps::default(),
            catalog: Arc::default(),
            catalog_version: 0,
            asked: 0,
            refreshed: 0,
            running: None,
            inside: false,
            canceller: None,
            breaker: None,
            gone: false,
        }));
        let worker = Worker { opener, limits, state: Arc::clone(&state), session: None, schema: None };
        std::thread::Builder::new()
            .name("wb-conn".into())
            .spawn(move || worker.serve(inbox))
            .expect("a thread starts");
        Self { orders, state }
    }

    pub fn run(&self, sql: &str, limit: u64) -> Arc<Run> {
        self.order(Run::new(sql.into(), limit, false))
    }

    /// Runs a query and keeps its result up to date until cancelled; the
    /// connection does nothing else meanwhile.
    pub fn live(&self, sql: &str) -> Arc<Run> {
        self.order(Run::new(sql.into(), 0, true))
    }

    fn order(&self, run: Run) -> Arc<Run> {
        let run = Arc::new(run);
        let closed = lock(&self.state).link == Link::Closed;
        if closed || self.orders.send(Order::Run(Arc::clone(&run))).is_err() {
            run.finish(Phase::Failed, Done::default(), Some(Failure::lost("the connection is closed")));
        }
        run
    }

    /// Has the catalog read anew; its number among those asked for.
    pub fn refresh(&self) -> u64 {
        let mut s = lock(&self.state);
        s.asked += 1;
        let _ = self.orders.send(Order::Catalog);
        s.asked
    }

    pub fn choose_schema(&self, name: &str) {
        let _ = self.orders.send(Order::Schema(name.into()));
    }

    pub fn catalog(&self) -> Arc<Catalog> {
        Arc::clone(&lock(&self.state).catalog)
    }

    /// Asks `run` to stop. What a server cannot be told stops at its next
    /// batch.
    pub fn cancel(&self, run: &Arc<Run>) {
        run.cancel.store(true, Ordering::Relaxed);
        let running = {
            let s = lock(&self.state);
            s.running.as_ref().is_some_and(|r| Arc::ptr_eq(r, run))
        };
        if !running {
            run.finish(Phase::Cancelled, Done::default(), None);
            return;
        }
        // It may talk to the server: not on the caller's thread.
        let (state, run) = (Arc::clone(&self.state), Arc::clone(run));
        std::thread::spawn(move || {
            loop {
                // Aimed while the run cannot give way to the next one.
                let stop = {
                    let s = lock(&state);
                    if !s.running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &run)) {
                        return;
                    }
                    let Some(aim) = &s.canceller else { return };
                    aim()
                };
                match stop {
                    Some(stop) => return stop(),
                    // Its statement is not sent yet.
                    None => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
    }

    /// Closes the connection, whatever it waits for: the way out when even
    /// cancelling does not help, broken off if it does not end by itself. An
    /// open transaction is the server's to roll back. What runs is asked to stop first: a server may
    /// not notice before its end that nobody waits for it.
    pub fn abandon(&self) {
        let (run, aim, breaker) = {
            let mut s = lock(&self.state);
            let _ = self.orders.send(Order::Leave);
            s.link = Link::Closed;
            s.since = Instant::now();
            s.doing = "";
            (s.running.take(), s.canceller.take(), s.breaker.take())
        };
        if let Some(run) = run {
            run.cancel.store(true, Ordering::Relaxed);
            let e = Failure::lost(format!("disconnected while it ran{}", doubt(&run.sql)));
            run.finish(Phase::Failed, Done::default(), Some(e));
        }
        if aim.is_none() && breaker.is_none() {
            return;
        }
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let until = Instant::now() + LEAVE;
            let mut aim = aim;
            while lock(&state).inside && Instant::now() < until {
                // The statement is the last one: the connection is closed.
                if let Some(stop) = aim.as_ref().and_then(|a| a()) {
                    aim = None;
                    std::thread::spawn(stop);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            // Out of its last statement it closes by itself.
            while !lock(&state).inside && !lock(&state).gone && Instant::now() < until + LEAVE / 2 {
                std::thread::sleep(Duration::from_millis(10));
            }
            if let Some(b) = breaker.filter(|_| !lock(&state).gone) {
                b();
            }
        });
    }

    /// Whether, once left, nothing of it is open any more: what never came
    /// to be connected has nothing to close.
    pub fn is_gone(&self) -> bool {
        let s = lock(&self.state);
        s.gone || s.link == Link::Closed && s.server.is_empty()
    }

    pub fn status(&self) -> ConnStatus {
        let s = lock(&self.state);
        let for_ms = s.since.elapsed().as_millis() as u64;
        let stalled = match s.link {
            Link::Connecting => for_ms > STALLED_MS,
            Link::Busy => match &s.running {
                Some(r) => r.status().stalled,
                None => for_ms > STALLED_MS,
            },
            _ => false,
        };
        ConnStatus {
            link: s.link,
            doing: s.doing,
            for_ms,
            stalled,
            error: s.error.clone(),
            txn: s.txn,
            server: s.server.clone(),
            caps: s.caps.clone(),
            catalog_version: s.catalog_version,
            refreshed: s.refreshed,
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.abandon();
    }
}

/// What a statement cut off may have left behind: it is never sent again on
/// its own.
fn doubt(sql: &str) -> &'static str {
    match crate::sql::first_word(sql).as_str() {
        "COMMIT" | "END" => "; whether the transaction was committed is not known",
        "SELECT" | "SHOW" | "EXPLAIN" | "VALUES" | "TABLE" | "BEGIN" | "START" | "ROLLBACK" | "SET" => "",
        _ => "; whether its changes were made is not known",
    }
}

struct Worker {
    opener: Opener,
    limits: Limits,
    state: Arc<Mutex<ConnState>>,
    session: Option<Box<dyn Session>>,
    /// The schema chosen: a new session gets it too.
    schema: Option<String>,
}

/// Runs a driver's code: a bug in it is an error, not the app's end.
fn guarded<T>(f: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = p
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| p.downcast_ref::<&str>().copied())
            .unwrap_or("no reason given");
        Err(Failure::lost(format!("the driver failed: {why}")))
    })
}

impl Worker {
    fn serve(mut self, inbox: Receiver<Order>) {
        if lock(&self.state).link != Link::Asleep && self.connect().is_ok() {
            self.read_catalog();
        }
        for order in inbox {
            if lock(&self.state).link == Link::Closed {
                if let Order::Run(r) = order {
                    let e = Failure::lost("the connection is closed");
                    r.finish(Phase::Failed, Done::default(), Some(e));
                }
                self.close();
                continue;
            }
            match order {
                Order::Leave => {}
                // Asked for with no connection: a wish to have one again.
                Order::Catalog => {
                    if self.session.is_some() || self.connect().is_ok() {
                        self.read_catalog();
                    }
                    lock(&self.state).refreshed += 1;
                }
                Order::Schema(name) => self.choose_schema(name),
                Order::Run(r) => self.execute(&r),
            }
        }
        self.close();
    }

    fn close(&mut self) {
        if let Some(s) = self.session.take() {
            let _ = guarded(|| {
                s.leave();
                Ok(())
            });
        }
        lock(&self.state).gone = true;
    }

    /// Changes the state, unless the connection was abandoned meanwhile.
    fn set(&self, f: impl FnOnce(&mut ConnState)) {
        let mut s = lock(&self.state);
        if s.link != Link::Closed {
            f(&mut s);
            s.since = Instant::now();
        }
    }

    fn connect(&mut self) -> Result<(), Failure> {
        self.set(|s| {
            s.link = Link::Connecting;
            s.doing = "connecting";
            s.error = None;
        });
        let schema = self.schema.clone();
        let open = || {
            let mut s = (self.opener)()?;
            // One that is not there any more must not keep us out.
            let not = match &schema {
                Some(name) => match s.choose_schema(name) {
                    Err(e) if e.lost => return Err(e),
                    r => r.err(),
                },
                None => None,
            };
            Ok((s, not))
        };
        match guarded(open) {
            Ok((session, not)) => {
                if not.is_some() {
                    self.schema = None;
                }
                self.set(|s| {
                    s.error = not;
                    s.link = Link::Ready;
                    s.doing = "";
                    s.server = session.server();
                    s.caps = session.caps();
                    s.txn = session.txn();
                    s.canceller = session.canceller();
                    s.breaker = session.breaker();
                });
                self.session = Some(session);
                Ok(())
            }
            Err(e) => {
                self.lose(e.clone());
                Err(e)
            }
        }
    }

    fn lose(&mut self, e: Failure) {
        self.session = None;
        self.set(|s| {
            s.link = Link::Lost;
            s.doing = "";
            s.error = Some(e);
            s.txn = Txn::Idle;
            s.canceller = None;
            s.breaker = None;
        });
    }

    fn choose_schema(&mut self, name: String) {
        if self.session.is_none() {
            self.schema = Some(name); // for the next one
            return;
        }
        self.set(|s| {
            s.link = Link::Busy;
            s.doing = "changing the schema";
        });
        let session = self.session.as_mut().expect("connected");
        match guarded(|| session.choose_schema(&name)) {
            Ok(()) => {
                self.schema = Some(name);
                self.set(|s| s.error = None);
                self.read_catalog();
            }
            Err(e) if e.lost => self.lose(e),
            Err(e) => self.set(|s| {
                s.link = Link::Ready;
                s.doing = "";
                s.error = Some(e);
            }),
        }
    }

    fn read_catalog(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        {
            let mut s = lock(&self.state);
            if s.link == Link::Closed || s.txn == Txn::Failed {
                return;
            }
            s.link = Link::Busy;
            s.doing = "reading the schema";
            s.since = Instant::now();
        }
        match guarded(|| session.catalog()) {
            Ok(c) => self.set(|s| {
                s.link = Link::Ready;
                s.doing = "";
                s.catalog = Arc::new(c);
                s.catalog_version += 1;
            }),
            Err(e) if e.lost => self.lose(e),
            Err(e) => self.set(|s| {
                s.link = Link::Ready;
                s.doing = "";
                s.error = Some(e);
            }),
        }
    }

    fn execute(&mut self, run: &Arc<Run>) {
        if lock(&run.state).phase.over() {
            return; // cancelled while queued
        }
        if self.session.is_none()
            && let Err(e) = self.connect()
        {
            run.finish(Phase::Failed, Done::default(), Some(e));
            return;
        }
        let session = self.session.as_mut().expect("connected");
        {
            let mut s = lock(&self.state);
            if s.link == Link::Closed {
                let e = Failure::lost("the connection is closed");
                run.finish(Phase::Failed, Done::default(), Some(e));
                return;
            }
            s.link = Link::Busy;
            s.doing = "running a statement";
            s.since = Instant::now();
            s.running = Some(Arc::clone(run));
            s.inside = true;
        }
        {
            let mut s = lock(&run.state);
            if s.phase == Phase::Queued {
                s.phase = Phase::Waiting;
            }
            s.started = Some(Instant::now());
        }
        run.sign();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("{}-{}.pages", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let (budget, spill) = (self.limits.memory, self.limits.spill.join(name));
        let end = if run.live {
            guarded(|| session.live(&run.sql, &mut |news| run.follow(news, budget, &spill)))
        } else {
            guarded(|| session.run(&run.sql, &mut Keeper { run, budget, spill }))
        };
        let txn = session.txn();
        let stopped = run.cancel.load(Ordering::Relaxed);
        // The connection first: who sees the run over may use it again.
        let mut lost = None;
        match &end {
            Err(e) if e.lost => lost = Some(e.clone()),
            _ => self.set(|s| {
                s.link = Link::Ready;
                s.doing = "";
                s.txn = txn;
            }),
        }
        {
            let mut s = lock(&self.state);
            (s.running, s.inside) = (None, false);
        }
        if let Some(e) = lost {
            self.lose(e);
        }
        match end {
            Ok(mut done) => {
                // What was kept: a batch cut at the limit counts as cut.
                if let Some(set) = run.result() {
                    done.count = set.usage().rows;
                }
                // A write that was over before it could be stopped is done.
                let cut = stopped && !run.live && run.result().is_some();
                run.finish(if cut { Phase::Cancelled } else { Phase::Done }, done, None);
            }
            Err(e) if stopped && !e.lost => run.finish(Phase::Cancelled, Done::default(), None),
            Err(mut e) => {
                if e.lost {
                    e.message.push_str(doubt(&run.sql));
                }
                run.finish(Phase::Failed, Done::default(), Some(e));
            }
        }
        if txn == Txn::Idle
            && matches!(crate::sql::first_word(&run.sql).as_str(), "CREATE" | "ALTER" | "DROP" | "COMMIT")
        {
            self.read_catalog();
        }
    }
}
