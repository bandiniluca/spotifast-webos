//! Symbols that Rust's std (glibc 2.17+) and the sdl2 crate (SDL 2.0.12+)
//! expect but older webOS releases lack. The SDK's glibc 2.12 sysroot is
//! deliberate: a binary linked against it loads on every webOS release,
//! while one linked against a newer glibc refuses to start on older TVs.
//!
//! The binary's own definitions win over a newer TV library's, so these must
//! behave like the real thing.

use std::ffi::{c_char, c_int, c_ulong, c_void};

unsafe extern "C" {
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn __errno_location() -> *mut c_int;
}

const O_RDONLY: c_int = 0;
const ENOENT: c_int = 2;

/// glibc 2.16's `getauxval`, read from `/proc/self/auxv`. std calls it
/// before `main` (stack-overflow handler setup), so it must not allocate.
#[unsafe(no_mangle)]
pub extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
    // 32-bit ARM: each entry is two native words (type, value).
    let mut buf = [0 as c_ulong; 128];
    unsafe {
        let fd = open(c"/proc/self/auxv".as_ptr(), O_RDONLY);
        if fd >= 0 {
            let bytes = read(fd, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf));
            close(fd);
            let words = (bytes.max(0) as usize) / std::mem::size_of::<c_ulong>();
            for pair in buf[..words].chunks_exact(2) {
                match pair[0] {
                    0 => break, // AT_NULL
                    key if key == kind => return pair[1],
                    _ => {}
                }
            }
        }
        *__errno_location() = ENOENT;
    }
    0
}

/// SDL 2.0.12's `SDL_Metal_DestroyView`. The sdl2 crate's `MetalView` drop
/// glue links it unconditionally, but webOS 5's LG SDL is 2.0.10 and Metal
/// views only exist on Apple platforms, so it is never called here. Without
/// this the loader refuses to start the binary on a CX.
#[unsafe(no_mangle)]
pub extern "C" fn SDL_Metal_DestroyView(_view: *mut c_void) {}
