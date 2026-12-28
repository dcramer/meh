use crate::{
    config::config_for,
    ts_strip::{MAIN, at_line},
};
use meh_proto::extension::TEST;
use serde::Serialize;
use serde_json::Value;
use std::{
    env::consts::OS,
    sync::{
        Arc, LazyLock, Mutex,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use wasmtime::{
    Caller, Engine, Extern, Instance, InstancePre, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, Trap, TypedFunc, UpdateDeadline,
};

const READY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/engine.cwasm"));
pub const MAX_MEMORY_BYTES: usize = 32 << 20;
const MOST_SAID: usize = 4 << 20;
const MOST_ASKED: usize = 256;
pub const DEFAULT_FUEL: u64 = 1_000_000_000;

const TOO_LONG: &str = "It took too long, so meh stopped it.";

type Trouble = wasmtime::Error;

pub struct Budget {
    work: Mutex<u64>,
    at_once: u64,
    until: Instant,
    _alarm: Sender<()>,
}

const UNTIL_THE_ALARM: u64 = 1;
const NEVER: u64 = u64::MAX / 2;
const RINGS_AGAIN_AFTER: Duration = Duration::from_secs(1);

fn alarm(engine: Engine, within: Duration) -> Sender<()> {
    let (alarm, is_over) = mpsc::channel();
    thread::spawn(move || {
        let mut next = within;
        while is_over.recv_timeout(next) == Err(RecvTimeoutError::Timeout) {
            engine.increment_epoch();
            next = RINGS_AGAIN_AFTER;
        }
    });
    alarm
}

impl Budget {
    pub fn new(work: u64, within: Duration) -> Self {
        Self::on(LOADED.module().engine(), work, within)
    }

    fn on(engine: &Engine, work: u64, within: Duration) -> Self {
        Self {
            work: Mutex::new(work),
            at_once: DEFAULT_FUEL,
            until: Instant::now() + within,
            _alarm: alarm(engine.clone(), within),
        }
    }

    #[cfg(test)]
    fn only_its_time(engine: &Engine, within: Duration) -> Arc<Self> {
        Arc::new(Self {
            at_once: u64::MAX,
            ..Self::on(engine, u64::MAX, within)
        })
    }

    fn is_late(&self) -> bool {
        Instant::now() >= self.until
    }

    fn left(&self) -> Result<u64, String> {
        let work = *self.work.lock().unwrap();
        match work > 0 && !self.is_late() {
            true => Ok(work),
            false => Err(TOO_LONG.to_owned()),
        }
    }

    pub fn is_spent(&self) -> bool {
        self.left().is_err()
    }

    fn spends(&self, work: u64) {
        let mut left = self.work.lock().unwrap();
        *left = left.saturating_sub(work);
    }
}

pub static MAX_TEST_DURATION: LazyLock<Duration> = LazyLock::new(|| config_for(OS).1);
static LOADED: LazyLock<InstancePre<Inside>> = LazyLock::new(|| loaded(READY, OS));

fn loaded(ready: &[u8], os: &str) -> InstancePre<Inside> {
    let engine = Engine::new(&config_for(os).0).expect("the engine's settings are fixed");
    let module = unsafe { Module::deserialize(&engine, ready) };
    let module = module.expect("the engine was compiled for this program");
    link(&engine)
        .and_then(|linker| linker.instantiate_pre(&module))
        .expect("the engine asks only for what's linked")
}

#[derive(Debug, PartialEq)]
pub struct HostCall {
    pub id: u32,
    pub words: String,
}

struct Inside {
    limits: StoreLimits,
    asked: Vec<HostCall>,
    ended: Option<Result<String, String>>,
}

pub struct WasmSandbox {
    store: Store<Inside>,
    memory: Memory,
    room: TypedFunc<u32, u32>,
    call: TypedFunc<(u32, u32), ()>,
    answer: TypedFunc<(u32, u32, u32, u32), ()>,
    budget: Option<Arc<Budget>>,
    is_a_test: bool,
}

pub struct CompiledSnapshot {
    memory: Vec<u8>,
    budget: Option<Arc<Budget>>,
    is_a_test: bool,
}

impl CompiledSnapshot {
    pub fn starts(&self) -> Result<WasmSandbox, String> {
        self.starts_with(self.budget.clone())
    }

    pub fn starts_with(&self, budget: Option<Arc<Budget>>) -> Result<WasmSandbox, String> {
        const PAGE: usize = 64 * 1024;
        let (mut sandbox, _) = WasmSandbox::empty(&LOADED)?;
        let has = sandbox.memory.data_size(&sandbox.store);
        let more = self.memory.len().saturating_sub(has) / PAGE;
        let grown = sandbox.memory.grow(&mut sandbox.store, more as u64);
        grown.map_err(|error| error.to_string())?;
        sandbox.memory.data_mut(&mut sandbox.store)[..self.memory.len()]
            .copy_from_slice(&self.memory);
        Ok(WasmSandbox {
            budget,
            is_a_test: self.is_a_test,
            ..sandbox
        })
    }
}

pub enum CallOutcome {
    Asks(Vec<HostCall>),
    Said(String),
    Failed(String),
}

impl WasmSandbox {
    pub fn around(code: &str, is_older: bool, budget: Option<Arc<Budget>>) -> Result<Self, String> {
        Self::within(&LOADED, [code], budget, |it, store, [(at, length)]| {
            it.get_typed_func(&mut *store, "load")?
                .call(store, (at, length, u32::from(is_older)))
        })
    }

    pub fn around_a_test(test: &str, main: &str, budget: Arc<Budget>) -> Result<Self, String> {
        let codes = [test, main];
        let sandbox = Self::within(&LOADED, codes, Some(budget), |it, store, [test, main]| {
            it.get_typed_func(&mut *store, "load_test")?
                .call(store, (test.0, test.1, main.0, main.1))
        });
        Ok(Self {
            is_a_test: true,
            ..sandbox?
        })
    }

    #[cfg(test)]
    pub fn with_only_its_time(code: &str, within: Duration) -> Result<Self, String> {
        let budget = Budget::only_its_time(LOADED.module().engine(), within);
        Self::around(code, false, Some(budget))
    }

    #[cfg(all(test, has_the_older_engine))]
    pub fn in_the_interpreter(code: &str, within: Duration) -> Result<Self, String> {
        static ITS: LazyLock<InstancePre<Inside>> = LazyLock::new(|| {
            loaded(
                include_bytes!(concat!(env!("OUT_DIR"), "/pulley.cwasm")),
                "macos",
            )
        });
        let budget = Budget::only_its_time(ITS.module().engine(), within);
        Self::within(&ITS, [code], Some(budget), |it, store, [(at, length)]| {
            it.get_typed_func(&mut *store, "load")?
                .call(store, (at, length, 0_u32))
        })
    }

    #[cfg(all(test, has_the_older_engine))]
    pub fn of_0_2_0(code: &str) -> Result<Self, String> {
        static OLDER: LazyLock<InstancePre<Inside>> =
            LazyLock::new(|| loaded(include_bytes!(concat!(env!("OUT_DIR"), "/older.cwasm")), OS));
        Self::within(&OLDER, [code], None, |it, store, [code]| {
            it.get_typed_func(&mut *store, "load")?.call(store, code)
        })
    }

    fn within<const N: usize>(
        engine: &InstancePre<Inside>,
        codes: [&str; N],
        budget: Option<Arc<Budget>>,
        load: impl FnOnce(&Instance, &mut Store<Inside>, [(u32, u32); N]) -> Result<(), Trouble>,
    ) -> Result<Self, String> {
        let (mut wall, it) = Self::empty(engine)?;
        if let Some(budget) = &budget {
            let fuel = wall.store.set_fuel(budget.at_once);
            fuel.map_err(|error| error.to_string())?;
        }
        wall.budget = budget;
        let mut there = [(0, 0); N];
        for (there, code) in there.iter_mut().zip(codes) {
            *there = wall.put(code)?;
        }
        wall.work(|store| load(&it, store, there))?;
        match wall.store.data_mut().ended.take() {
            Some(Err(why)) => Err(in_a_line(&why)),
            _ => Ok(wall),
        }
    }

    fn empty(engine: &InstancePre<Inside>) -> Result<(Self, Instance), String> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .build();
        let inside = Inside {
            limits,
            asked: vec![],
            ended: None,
        };
        let mut store = Store::new(engine.module().engine(), inside);
        store.limiter(|inside| &mut inside.limits);
        store.set_epoch_deadline(NEVER);
        Self::build(engine, store).map_err(|error| error.to_string())
    }

    fn build(
        engine: &InstancePre<Inside>,
        mut store: Store<Inside>,
    ) -> Result<(Self, Instance), Trouble> {
        store.set_fuel(DEFAULT_FUEL)?;
        let it = engine.instantiate(&mut store)?;
        it.get_typed_func::<(), ()>(&mut store, "_initialize")?
            .call(&mut store, ())?;
        let memory = it.get_memory(&mut store, "memory");
        let sandbox = Self {
            memory: memory.ok_or_else(|| Trouble::msg("the engine has no memory"))?,
            room: it.get_typed_func(&mut store, "room")?,
            call: it.get_typed_func(&mut store, "call")?,
            answer: it.get_typed_func(&mut store, "answer")?,
            budget: None,
            is_a_test: false,
            store,
        };
        Ok((sandbox, it))
    }

    pub fn ready(&self) -> CompiledSnapshot {
        CompiledSnapshot {
            memory: self.memory.data(&self.store).to_vec(),
            budget: self.budget.clone(),
            is_a_test: self.is_a_test,
        }
    }

    pub fn ready_without_budget(&self) -> CompiledSnapshot {
        CompiledSnapshot {
            memory: self.memory.data(&self.store).to_vec(),
            budget: None,
            is_a_test: self.is_a_test,
        }
    }

    pub fn has_asked(&self) -> bool {
        !self.store.data().asked.is_empty()
    }

    pub fn call(&mut self, call: &impl Serialize) -> Result<CallOutcome, String> {
        self.store
            .set_fuel(DEFAULT_FUEL)
            .map_err(|error| error.to_string())?;
        let words = serde_json::to_string(call).map_err(|error| error.to_string())?;
        let words = self.put(&words)?;
        let call = self.call.clone();
        self.work(|store| call.call(store, words))?;
        self.outcome()
    }

    pub fn answers(
        &mut self,
        all: impl IntoIterator<Item = (u32, Result<Value, String>)>,
    ) -> Result<CallOutcome, String> {
        let mut more = vec![];
        let mut ended = None;
        for (id, answer) in all {
            match self.answer(id, answer)? {
                CallOutcome::Asks(asks) => more.extend(asks),
                done => ended = Some(done),
            }
        }
        Ok(ended.unwrap_or(CallOutcome::Asks(more)))
    }

    pub fn answer(
        &mut self,
        id: u32,
        answer: Result<Value, String>,
    ) -> Result<CallOutcome, String> {
        let (is_good, words) = match answer {
            Ok(value) => (1, value.to_string()),
            Err(why) => (0, why),
        };
        let (at, length) = self.put(&words)?;
        let answer = self.answer.clone();
        self.work(|store| answer.call(store, (id, is_good, at, length)))?;
        self.outcome()
    }

    fn outcome(&mut self) -> Result<CallOutcome, String> {
        let inside = self.store.data_mut();
        match inside.ended.take() {
            Some(Ok(words)) => Ok(CallOutcome::Said(words)),
            Some(Err(why)) => Ok(CallOutcome::Failed(in_a_line(&why))),
            None => Ok(CallOutcome::Asks(std::mem::take(&mut inside.asked))),
        }
    }

    fn put(&mut self, words: &str) -> Result<(u32, u32), String> {
        let length = u32::try_from(words.len()).map_err(|error| error.to_string())?;
        let room = self.room.clone();
        let at = self.work(|store| room.call(store, length))?;
        self.memory
            .write(&mut self.store, at as usize, words.as_bytes())
            .map_err(|error| error.to_string())?;
        Ok((at, length))
    }

    fn work<T>(
        &mut self,
        run: impl FnOnce(&mut Store<Inside>) -> Result<T, Trouble>,
    ) -> Result<T, String> {
        let had = match &self.budget {
            Some(budget) if self.is_a_test => budget.at_once,
            _ => self.store.get_fuel().unwrap_or_default(),
        };
        let left = match &self.budget {
            Some(budget) => {
                self.store.set_epoch_deadline(UNTIL_THE_ALARM);
                let its = budget.clone();
                self.store.epoch_deadline_callback(move |_| {
                    Ok(match its.is_late() {
                        true => UpdateDeadline::Interrupt,
                        false => UpdateDeadline::Continue(UNTIL_THE_ALARM),
                    })
                });
                had.min(budget.left()?)
            }
            None => had,
        };
        let fuel = |store: &mut Store<Inside>, fuel| {
            store.set_fuel(fuel).map_err(|error| error.to_string())
        };
        fuel(&mut self.store, left)?;
        let ran = run(&mut self.store);
        let used = left - self.store.get_fuel().unwrap_or_default();
        fuel(&mut self.store, had - used)?;
        if let Some(budget) = &self.budget {
            budget.spends(used);
        }
        ran.map_err(|error| match error.downcast_ref() {
            Some(Trap::OutOfFuel | Trap::Interrupt) => TOO_LONG.to_owned(),
            Some(_) => "It broke, so meh stopped it. It may have run out of memory.".to_owned(),
            None => error.to_string(),
        })
    }
}

fn line_in<'a>(frame: &'a str, file: &str) -> Option<&'a str> {
    let (before, after) = frame.split_once(MAIN)?;
    if before.ends_with("test/") != (file == TEST) {
        return None;
    }
    let after = after.strip_prefix(':')?;
    let digits = after.find(|it: char| !it.is_ascii_digit());
    Some(&after[..digits.unwrap_or(after.len())])
}

fn in_a_line(why: &str) -> String {
    let (words, stack) = why.split_once("\n    at ").unwrap_or((why, ""));
    let frames = || stack.lines();
    let test = frames().position(|frame| line_in(frame, TEST).is_some());
    let before = frames().take(test.unwrap_or(usize::MAX));
    let mut before = before.filter_map(|frame| line_in(frame, MAIN));
    let main = before.next();
    let test = test.and_then(|at| line_in(frames().nth(at)?, TEST));
    let words = main.map_or_else(
        || words.trim().to_owned(),
        |line| at_line(words, MAIN, line),
    );
    test.map_or(words.clone(), |line| at_line(&words, TEST, line))
}

fn memory(caller: &mut Caller<'_, Inside>) -> Result<Memory, Trouble> {
    match caller.get_export("memory") {
        Some(Extern::Memory(memory)) => Ok(memory),
        _ => Err(Trouble::msg("the engine has no memory")),
    }
}

fn words(caller: &mut Caller<'_, Inside>, at: u32, length: u32) -> Result<String, Trouble> {
    let length = length as usize;
    if length > MOST_SAID {
        return Err(Trouble::msg("It said more than 4 MB at once."));
    }
    let at = at as usize;
    let bytes = memory(caller)?.data(&caller).get(at..at + length);
    let bytes = bytes.ok_or_else(|| Trouble::msg("that's outside its memory"))?;
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

fn link(engine: &Engine) -> Result<Linker<Inside>, Trouble> {
    const BAD_FILE: i32 = 8;
    let mut linker = Linker::<Inside>::new(engine);
    linker.func_wrap(
        "meh",
        "ask",
        |mut caller: Caller<'_, Inside>, id: u32, at: u32, length: u32| {
            let words = words(&mut caller, at, length)?;
            let asked = &mut caller.data_mut().asked;
            let so_far: usize = asked.iter().map(|asked| asked.words.len()).sum();
            if asked.len() == MOST_ASKED || so_far + words.len() > MOST_SAID {
                return Err(Trouble::msg("It asked for too much at once."));
            }
            asked.push(HostCall { id, words });
            Ok(())
        },
    )?;
    linker.func_wrap(
        "meh",
        "done",
        |mut caller: Caller<'_, Inside>, at: u32, length: u32| {
            let words = words(&mut caller, at, length)?;
            caller.data_mut().ended = Some(Ok(words));
            Ok(())
        },
    )?;
    linker.func_wrap(
        "meh",
        "failed",
        |mut caller: Caller<'_, Inside>, at: u32, length: u32| {
            let words = words(&mut caller, at, length)?;
            caller.data_mut().ended = Some(Err(words));
            Ok(())
        },
    )?;
    let system = "wasi_snapshot_preview1";
    let fill = |mut caller: Caller<'_, Inside>, at: u32, bytes: &[u8]| {
        memory(&mut caller)?.write(&mut caller, at as usize, bytes)?;
        Ok(0)
    };
    linker.func_wrap(
        system,
        "random_get",
        move |caller: Caller<'_, Inside>, at: u32, length: u32| {
            const MOST_CHANCE: u32 = 256;
            if length > MOST_CHANCE {
                return Err(Trouble::msg("that's too much chance at once"));
            }
            let bytes: Vec<u8> = (0..length).map(|_| rand::random()).collect();
            fill(caller, at, &bytes)
        },
    )?;
    linker.func_wrap(
        system,
        "clock_time_get",
        move |caller: Caller<'_, Inside>, _: i32, _: i64, at: u32| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let now = now.map_or(0, |now| now.as_nanos() as u64);
            fill(caller, at, &now.to_le_bytes())
        },
    )?;
    linker.func_wrap(
        system,
        "environ_sizes_get",
        |mut caller: Caller<'_, Inside>, count: u32, size: u32| {
            for at in [count, size] {
                memory(&mut caller)?.write(&mut caller, at as usize, &0_u32.to_le_bytes())?;
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(system, "environ_get", |_: i32, _: i32| 0)?;
    linker.func_wrap(system, "fd_close", |_: i32| BAD_FILE)?;
    linker.func_wrap(system, "fd_fdstat_get", |_: i32, _: i32| BAD_FILE)?;
    linker.func_wrap(system, "fd_seek", |_: i32, _: i64, _: i32, _: i32| BAD_FILE)?;
    linker.func_wrap(system, "fd_write", |_: i32, _: i32, _: i32, _: i32| {
        BAD_FILE
    })?;
    linker.func_wrap(system, "proc_exit", |_: i32| -> Result<(), Trouble> {
        Err(Trouble::msg("It stopped itself."))
    })?;
    Ok(linker)
}
