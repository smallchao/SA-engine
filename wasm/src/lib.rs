//! SA-engine 的网页演示后端。
//!
//! 不用 wasm-bindgen：只导出几个 C 接口，参数和结果都是 UTF-8 JSON 放在线性内存里，
//! 网页侧约四十行胶水就能调（见 `demo/src/engine.ts`）。这样构建只要 `cargo` 和 `wasm32-unknown-unknown`，不用额外工具。
//!
//! 调用约定：先 `sa_alloc` 申请内存、把输入写进去，调用函数；函数返回结果的字节数，
//! 结果放在内部缓冲区，用 `sa_result_ptr` 取地址读出来。结果总是 `{"ok":true,"state":{…}}` 或 `{"ok":false,"error":"…"}`。

pub mod session;

use std::cell::RefCell;

use serde_json::{json, Value};
use session::Session;

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn finish(r: Result<(), String>) -> usize {
    let v: Value = match r {
        Ok(()) => SESSION.with(|s| json!({ "ok": true, "state": s.borrow().state() })),
        Err(e) => json!({ "ok": false, "error": e }),
    };
    let bytes = serde_json::to_vec(&v).unwrap_or_default();
    let n = bytes.len();
    RESULT.with(|r| *r.borrow_mut() = bytes);
    n
}

/// 读取一段输入（调用方写进 `sa_alloc` 出来的内存）。
///
/// # Safety
/// `ptr` 必须指向 `len` 个有效字节。
unsafe fn input<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).map_err(|_| "输入不是 UTF-8".to_string())
}

#[no_mangle]
pub extern "C" fn sa_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr`、`len` 必须是 `sa_alloc(len)` 给出的。
#[no_mangle]
pub unsafe extern "C" fn sa_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
}

#[no_mangle]
pub extern "C" fn sa_result_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}

/// 装入牌包（每张牌前有一行 `@@@@ card`，衍生物前是 `@@@@ token <名>`）。
///
/// # Safety
/// 见 [`input`]。
#[no_mangle]
pub unsafe extern "C" fn sa_load(ptr: *const u8, len: usize) -> usize {
    finish(input(ptr, len).map(|t| {
        SESSION.with(|s| s.borrow_mut().load(t));
    }))
}

/// 开一局：`{"decks":[["Mountain",…],["Forest",…]],"seed":42}`。
///
/// # Safety
/// 见 [`input`]。
#[no_mangle]
pub unsafe extern "C" fn sa_new_game(ptr: *const u8, len: usize) -> usize {
    finish(input(ptr, len).and_then(|t| SESSION.with(|s| s.borrow_mut().new_game(t))))
}

/// 交一个答案（JSON，就是引擎的 `Action`）。
///
/// # Safety
/// 见 [`input`]。
#[no_mangle]
pub unsafe extern "C" fn sa_act(ptr: *const u8, len: usize) -> usize {
    finish(input(ptr, len).and_then(|t| SESSION.with(|s| s.borrow_mut().act(t))))
}

/// 用引擎的缺省答案回答现在的问题。
#[no_mangle]
pub extern "C" fn sa_auto() -> usize {
    finish(SESSION.with(|s| s.borrow_mut().auto()))
}

/// 只取当前局面，不推进。
#[no_mangle]
pub extern "C" fn sa_state() -> usize {
    finish(Ok(()))
}
