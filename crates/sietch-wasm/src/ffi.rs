//! The bytes between JavaScript and [`crate::call_json`]: JavaScript asks
//! for an input buffer, writes a JSON call into it, runs it, and reads the
//! JSON answer from the output buffer. Both buffers are plain `Vec`s that
//! only Rust allocates, so no pointer from JavaScript is ever dereferenced.

use std::cell::RefCell;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Makes the input buffer `len` bytes long and returns where it starts, for
/// JavaScript to write the call into.
#[expect(
    unsafe_code,
    reason = "exporting a function to JavaScript needs `no_mangle`; nothing unsafe happens in it"
)]
#[unsafe(no_mangle)]
pub extern "C" fn sietch_input(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|input| {
        input.clear();
        input.resize(len, 0);
        input.as_mut_ptr()
    })
}

/// Answers the call in the input buffer; returns the answer's length.
#[expect(
    unsafe_code,
    reason = "exporting a function to JavaScript needs `no_mangle`; nothing unsafe happens in it"
)]
#[unsafe(no_mangle)]
pub extern "C" fn sietch_call() -> usize {
    let answer = INPUT.with_borrow(|input| crate::call_json(input));
    OUTPUT.with_borrow_mut(|output| {
        *output = answer;
        output.len()
    })
}

/// Where the answer starts.
#[expect(
    unsafe_code,
    reason = "exporting a function to JavaScript needs `no_mangle`; nothing unsafe happens in it"
)]
#[unsafe(no_mangle)]
pub extern "C" fn sietch_output() -> *const u8 {
    OUTPUT.with_borrow(|output| output.as_ptr())
}
