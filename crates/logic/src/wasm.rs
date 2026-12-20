//! Single invocation per instance. The host copies messages through linear memory.
//! No filesystem, network, clock, environment, or WASI imports.
use protocol::{Input, Request, Response};
use std::cell::RefCell;

#[link(wasm_import_module = "hud")]
unsafe extern "C" {
    fn ask(ptr: *const u8, len: u32) -> u32;
    fn receive(ptr: *mut u8, len: u32);
}
thread_local! {static MESSAGE:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())};}
const MAX: usize = 8 * 1024 * 1024;

#[unsafe(no_mangle)]
pub extern "C" fn allocate(len: u32) -> u32 {
    assert!(len as usize <= MAX);
    MESSAGE.with_borrow_mut(|buf| {
        buf.resize(len as usize, 0);
        buf.as_mut_ptr() as u32
    })
}
fn request(req: Request) -> Response {
    let bytes = serde_json::to_vec(&req).unwrap();
    if bytes.len() > MAX {
        return Response::Null;
    }
    // SAFETY: the host reads exactly this slice before returning the response length.
    let size = unsafe { ask(bytes.as_ptr(), bytes.len() as u32) };
    assert!(size as usize <= MAX);
    let mut buf = vec![0u8; size as usize];
    // SAFETY: the host copies the checked response into this live allocation.
    unsafe { receive(buf.as_mut_ptr(), size) };
    serde_json::from_slice(&buf).unwrap()
}

#[unsafe(no_mangle)]
pub extern "C" fn execute() -> u64 {
    let input: Input = MESSAGE.with_borrow(|b| serde_json::from_slice(b).unwrap());
    let out = crate::run(input, &mut request);
    MESSAGE.with_borrow_mut(|buf| {
        buf.clear();
        serde_json::to_writer(&mut *buf, &out).unwrap();
        assert!(buf.len() <= MAX);
        ((buf.as_ptr() as u64) << 32) | buf.len() as u64
    })
}
