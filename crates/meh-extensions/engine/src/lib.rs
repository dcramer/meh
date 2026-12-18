use rquickjs::{
    CatchResultExt as _, CaughtError, Context, Ctx, Function, Module, Runtime,
    context::EvalOptions,
    loader::{BuiltinLoader, BuiltinResolver},
};
use std::cell::RefCell;

const MEH: &str = include_str!("meh.js");
const HOST: &str = include_str!("host.js");
const LENDS: &str = "import { visible } from \"meh\"; globalThis.__visible = visible;";
const STACK: usize = 512 * 1024;

#[link(wasm_import_module = "meh")]
unsafe extern "C" {
    fn ask(id: u32, words: *const u8, length: usize);
    fn done(words: *const u8, length: usize);
    fn failed(words: *const u8, length: usize);
}

thread_local! {
    static ENGINE: RefCell<Option<Context>> = const { RefCell::new(None) };
}

fn say(how: unsafe extern "C" fn(*const u8, usize), words: &str) {
    unsafe { how(words.as_ptr(), words.len()) }
}

fn trouble(error: CaughtError<'_>) -> String {
    match error {
        CaughtError::Exception(it) => {
            let words = it.message().unwrap_or_default();
            let stack = it.stack().unwrap_or_default();
            format!("{words}\n{stack}")
        }
        CaughtError::Value(it) => it
            .as_string()
            .and_then(|it| it.to_string().ok())
            .unwrap_or_else(|| "it threw something that isn't an error".to_owned()),
        CaughtError::Error(it) => it.to_string(),
    }
}

fn start(code: String) -> rquickjs::Result<Context> {
    let runtime = Runtime::new()?;
    runtime.set_max_stack_size(STACK);
    runtime.set_loader(
        BuiltinResolver::default().with_module("meh"),
        BuiltinLoader::default().with_module("meh", MEH),
    );
    let context = Context::full(&runtime)?;
    context.with(|ctx| {
        let globals = ctx.globals();
        let asks = |id: u32, words: String| unsafe { ask(id, words.as_ptr(), words.len()) };
        globals.set("__ask", Function::new(ctx.clone(), asks)?)?;
        let is_done = |words: String| say(done, &words);
        globals.set("__done", Function::new(ctx.clone(), is_done)?)?;
        let has_failed = |words: String| say(failed, &words);
        globals.set("__failed", Function::new(ctx.clone(), has_failed)?)?;
        let lends = Module::evaluate(ctx.clone(), "host.ts", LENDS)?;
        lends.finish::<()>()?;
        let mut options = EvalOptions::default();
        options.global = true;
        ctx.eval_with_options::<(), _>(HOST, options)?;
        let load = || {
            let module = Module::declare(ctx.clone(), "main.ts", code)?;
            let (module, loaded) = module.eval()?;
            loaded.finish::<()>()?;
            let it: rquickjs::Value = module.get("default")?;
            ctx.globals().get::<_, Function>("__load")?.call::<_, ()>((it,))
        };
        if let Err(error) = load().catch(&ctx) {
            say(failed, &trouble(error));
        }
        rquickjs::Result::Ok(())
    })?;
    Ok(context)
}

fn within(run: impl FnOnce(&Ctx<'_>) -> rquickjs::Result<()>) {
    ENGINE.with_borrow(|engine| {
        let Some(context) = engine else { return };
        context.with(|ctx| {
            if let Err(error) = run(&ctx).catch(&ctx) {
                say(failed, &trouble(error));
            }
            while ctx.drain_jobs().is_err() {}
        });
    });
}

unsafe fn taken(words: *mut u8, length: usize) -> String {
    let bytes = unsafe { Vec::from_raw_parts(words, length, length) };
    String::from_utf8_lossy(&bytes).into_owned()
}

#[unsafe(no_mangle)]
pub extern "C" fn room(length: usize) -> *mut u8 {
    let mut bytes = vec![0; length].into_boxed_slice();
    let at = bytes.as_mut_ptr();
    std::mem::forget(bytes);
    at
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn load(words: *mut u8, length: usize) {
    let code = unsafe { taken(words, length) };
    match start(code) {
        Ok(context) => ENGINE.set(Some(context)),
        Err(error) => say(failed, &error.to_string()),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn call(words: *mut u8, length: usize) {
    let words = unsafe { taken(words, length) };
    within(|ctx| ctx.globals().get::<_, Function>("__call")?.call((words,)));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn answer(id: u32, is_good: u32, words: *mut u8, length: usize) {
    let words = unsafe { taken(words, length) };
    within(|ctx| {
        let answered: Function = ctx.globals().get("__answer")?;
        answered.call((id, is_good != 0, words))
    });
}
