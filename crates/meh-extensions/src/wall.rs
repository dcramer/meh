use crate::{config::config_for, strip::at_line};
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;
use wasmtime::{
    Caller, Engine, Extern, Instance, InstancePre, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

const READY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/engine.cwasm"));
pub const MOST_MEMORY: usize = 32 << 20;
const MOST_SAID: usize = 4 << 20;
const MOST_ASKED: usize = 256;
pub const MOST_WORK: u64 = 1_000_000_000;

type Trouble = wasmtime::Error;

static LOADED: LazyLock<InstancePre<Inside>> = LazyLock::new(|| loaded(READY));

fn loaded(ready: &[u8]) -> InstancePre<Inside> {
    let engine =
        Engine::new(&config_for(std::env::consts::OS)).expect("the engine's settings are fixed");
    let module = unsafe { Module::deserialize(&engine, ready) };
    let module = module.expect("the engine was compiled for this program");
    link(&engine)
        .and_then(|linker| linker.instantiate_pre(&module))
        .expect("the engine asks only for what's linked")
}

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub id: u32,
    pub words: String,
}

struct Inside {
    limits: StoreLimits,
    asked: Vec<Asked>,
    ended: Option<Result<String, String>>,
}

pub struct Wall {
    store: Store<Inside>,
    memory: Memory,
    room: TypedFunc<u32, u32>,
    call: TypedFunc<(u32, u32), ()>,
    answer: TypedFunc<(u32, u32, u32, u32), ()>,
}

pub enum Now {
    Asks(Vec<Asked>),
    Said(String),
    Failed(String),
}

impl Wall {
    pub fn around(code: &str, is_older: bool) -> Result<Self, String> {
        Self::within(&LOADED, code, |it, store, (at, length)| {
            it.get_typed_func(&mut *store, "load")?
                .call(store, (at, length, u32::from(is_older)))
        })
    }

    #[cfg(all(test, has_the_older_engine))]
    pub fn of_0_2_0(code: &str) -> Result<Self, String> {
        static OLDER: LazyLock<InstancePre<Inside>> =
            LazyLock::new(|| loaded(include_bytes!(concat!(env!("OUT_DIR"), "/older.cwasm"))));
        Self::within(&OLDER, code, |it, store, code| {
            it.get_typed_func(&mut *store, "load")?.call(store, code)
        })
    }

    fn within(
        engine: &InstancePre<Inside>,
        code: &str,
        load: impl FnOnce(&Instance, &mut Store<Inside>, (u32, u32)) -> Result<(), Trouble>,
    ) -> Result<Self, String> {
        let limits = StoreLimitsBuilder::new().memory_size(MOST_MEMORY).build();
        let inside = Inside {
            limits,
            asked: vec![],
            ended: None,
        };
        let mut store = Store::new(engine.module().engine(), inside);
        store.limiter(|inside| &mut inside.limits);
        let built = Self::build(engine, store);
        let (mut wall, it) = built.map_err(|error| error.to_string())?;
        let code = wall.put(code)?;
        wall.work(|store| load(&it, store, code))?;
        match wall.store.data_mut().ended.take() {
            Some(Err(why)) => Err(in_a_line(&why)),
            _ => Ok(wall),
        }
    }

    fn build(
        engine: &InstancePre<Inside>,
        mut store: Store<Inside>,
    ) -> Result<(Self, Instance), Trouble> {
        store.set_fuel(MOST_WORK)?;
        let it = engine.instantiate(&mut store)?;
        it.get_typed_func::<(), ()>(&mut store, "_initialize")?
            .call(&mut store, ())?;
        let memory = it.get_memory(&mut store, "memory");
        let wall = Self {
            memory: memory.ok_or_else(|| Trouble::msg("the engine has no memory"))?,
            room: it.get_typed_func(&mut store, "room")?,
            call: it.get_typed_func(&mut store, "call")?,
            answer: it.get_typed_func(&mut store, "answer")?,
            store,
        };
        Ok((wall, it))
    }

    pub fn call(&mut self, call: &impl Serialize) -> Result<Now, String> {
        self.store
            .set_fuel(MOST_WORK)
            .map_err(|error| error.to_string())?;
        let words = serde_json::to_string(call).map_err(|error| error.to_string())?;
        let words = self.put(&words)?;
        let call = self.call.clone();
        self.work(|store| call.call(store, words))?;
        self.now()
    }

    pub fn answer(&mut self, id: u32, answer: Result<Value, String>) -> Result<Now, String> {
        let (is_good, words) = match answer {
            Ok(value) => (1, value.to_string()),
            Err(why) => (0, why),
        };
        let (at, length) = self.put(&words)?;
        let answer = self.answer.clone();
        self.work(|store| answer.call(store, (id, is_good, at, length)))?;
        self.now()
    }

    fn now(&mut self) -> Result<Now, String> {
        let inside = self.store.data_mut();
        match inside.ended.take() {
            Some(Ok(words)) => Ok(Now::Said(words)),
            Some(Err(why)) => Ok(Now::Failed(in_a_line(&why))),
            None => Ok(Now::Asks(std::mem::take(&mut inside.asked))),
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
        run(&mut self.store).map_err(|error| match error.downcast_ref() {
            Some(wasmtime::Trap::OutOfFuel) => "It took too long, so meh stopped it.".to_owned(),
            Some(_) => "It broke, so meh stopped it. It may have run out of memory.".to_owned(),
            None => error.to_string(),
        })
    }
}

fn in_a_line(why: &str) -> String {
    let (words, stack) = why.split_once("\n    at ").unwrap_or((why, ""));
    let words = words.trim();
    let line = stack.split_once("main.ts:").map(|(_, after)| {
        let digits = after.find(|it: char| !it.is_ascii_digit());
        &after[..digits.unwrap_or(after.len())]
    });
    line.map_or_else(|| words.to_owned(), |line| at_line(words, line))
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
            asked.push(Asked { id, words });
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
