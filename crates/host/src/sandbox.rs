use anyhow::{Result, ensure};
use protocol::{Input, Output, Request, Response};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use wasmi::{
    Caller, CompilationMode, Config, Engine, Error, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

pub const MODULE: &[u8] = include_bytes!(concat!(
    env!("OUT_DIR"),
    "/wasm32-unknown-unknown/release/logic.wasm"
));
const MAX: usize = 8 << 20;

struct State<'a> {
    handler: &'a mut dyn FnMut(Request) -> Response,
    pending: Option<Vec<u8>>,
    limits: StoreLimits,
    deadline: Instant,
    remaining: usize,
}
fn engine() -> Engine {
    let mut cfg = Config::default();
    cfg.compilation_mode(CompilationMode::Lazy)
        .consume_fuel(true);
    Engine::new(&cfg)
}
fn request(mut caller: Caller<'_, State<'_>>, ptr: u32, len: u32) -> Result<u32, Error> {
    if len as usize > MAX
        || caller.data().pending.is_some()
        || Instant::now() > caller.data().deadline
        || caller.data().remaining == 0
    {
        return Err(Error::new("request limit exceeded"));
    }
    caller.data_mut().remaining -= 1;
    let mem = caller
        .get_export("memory")
        .and_then(|v| v.into_memory())
        .ok_or_else(|| Error::new("no memory"))?;
    let bytes = mem
        .data(&caller)
        .get(ptr as usize..ptr as usize + len as usize)
        .ok_or_else(|| Error::new("request outside memory"))?;
    let req = serde_json::from_slice(bytes).map_err(|_| Error::new("invalid request"))?;
    let response = (caller.data_mut().handler)(req);
    let bytes = serde_json::to_vec(&response).map_err(|_| Error::new("invalid response"))?;
    if bytes.len() > MAX {
        return Err(Error::new("resource exceeds limit"));
    }
    let size = bytes.len() as u32;
    caller.data_mut().pending = Some(bytes);
    Ok(size)
}
fn receive(mut caller: Caller<'_, State<'_>>, ptr: u32, len: u32) -> Result<(), Error> {
    let bytes = caller
        .data_mut()
        .pending
        .take()
        .filter(|b| b.len() == len as usize)
        .ok_or_else(|| Error::new("mismatched reply length"))?;
    let mem = caller
        .get_export("memory")
        .and_then(|v| v.into_memory())
        .ok_or_else(|| Error::new("no memory"))?;
    mem.write(&mut caller, ptr as usize, &bytes)?;
    Ok(())
}
fn invoke(
    module: &Module,
    input: &Input,
    handler: &mut dyn FnMut(Request) -> Response,
    fuel: u64,
) -> Result<Output> {
    let engine = module.engine();
    let state = State {
        handler,
        pending: None,
        limits: StoreLimitsBuilder::new()
            .memory_size(128 << 20)
            .instances(1)
            .memories(1)
            .tables(2)
            .table_elements(100_000)
            .build(),
        deadline: Instant::now() + Duration::from_secs(10),
        remaining: 8192,
    };
    let mut store = Store::new(engine, state);
    store.limiter(|s| &mut s.limits);
    store.set_fuel(fuel)?;
    let mut linker = Linker::new(engine);
    linker
        .func_wrap("hud", "ask", request)?
        .func_wrap("hud", "receive", receive)?;
    let instance = linker
        .instantiate(&mut store, module)?
        .ensure_no_start(&mut store)?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| anyhow::anyhow!("missing memory"))?;
    let bytes = serde_json::to_vec(input)?;
    ensure!(bytes.len() <= MAX, "input too large");
    let ptr = instance
        .get_typed_func::<u32, u32>(&store, "allocate")?
        .call(&mut store, bytes.len() as u32)?;
    memory.write(&mut store, ptr as usize, &bytes)?;
    let result = instance
        .get_typed_func::<(), u64>(&store, "execute")?
        .call(&mut store, ())?;
    let (p, n) = ((result >> 32) as usize, result as u32 as usize);
    ensure!(n <= MAX, "oversize guest output");
    let data = memory
        .data(&store)
        .get(p..p + n)
        .ok_or_else(|| anyhow::anyhow!("invalid output"))?;
    Ok(serde_json::from_slice(data)?)
}
pub fn execute(input: &Input, handler: &mut dyn FnMut(Request) -> Response) -> Result<Output> {
    static COMPILED: OnceLock<Result<Module, String>> = OnceLock::new();
    let module = COMPILED
        .get_or_init(|| Module::new(&engine(), MODULE).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    invoke(module, input, handler, 2_000_000_000)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denied_io() {
        let input = Input {
            stdin: Response::Null,
            command: vec![],
            facts: Response::Null,
            columns: None,
            now: 0,
        };
        for (extra, body) in [
            (
                r#"(import "wasi_snapshot_preview1" "fd_write" (func))"#,
                "i64.const 0",
            ),
            ("", "(loop br 0) unreachable"),
            ("", "i64.const -1"),
            (
                r#"(import "hud" "ask" (func $r (param i32 i32) (result i32)))"#,
                "i32.const -1 i32.const 8 call $r drop i64.const 0",
            ),
        ] {
            let wasm=wat::parse_str(format!(r#"(module {extra} (memory (export "memory") 1) (func (export "allocate") (param i32) (result i32) i32.const 0) (func (export "execute") (result i64) {body}))"#)).unwrap();
            let m = Module::new(&engine(), &wasm[..]).unwrap();
            assert!(invoke(&m, &input, &mut |_| panic!("unexpected host call"), 5000).is_err());
        }
    }
}
