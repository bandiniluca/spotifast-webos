//! What LG's webOS TVs need from Spotifast that desktop Linux does not.
//!
//! Only built for the webOS target (`target_vendor = "webos"`, see
//! `webos/PORTING.md`).

pub mod host;

/// Library functions newer than the TVs have: glibc's beyond the webOS
/// SDK's glibc 2.12, and SDL's beyond webOS 5's SDL 2.0.10. The SDK's old
/// sysroot is deliberate: a binary linked against it loads on every webOS
/// release, while one linked against a newer glibc refuses to start on
/// older TVs. Rust's std, ring and fastframe-audio call these directly, so
/// the binary carries them. Its own definitions win over a newer TV glibc's,
/// so each behaves like the real one.
mod glibc_compat {
    use std::ffi::{c_ulong, c_void};

    /// glibc 2.16's `getauxval`, read from `/proc/self/auxv`. std calls it
    /// before `main` (stack-overflow handler setup), so it must not
    /// allocate; ring asks it for `AT_HWCAP` to find NEON.
    #[unsafe(no_mangle)]
    pub extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
        // 32-bit ARM: each entry is two native words, type then value.
        let mut buf = [0 as c_ulong; 128];
        // SAFETY: reads at most `size_of_val(&buf)` bytes into the stack
        // buffer from a file this process may always read, and closes it.
        unsafe {
            let fd = libc::open(c"/proc/self/auxv".as_ptr(), libc::O_RDONLY);
            if fd >= 0 {
                let bytes = libc::read(
                    fd,
                    buf.as_mut_ptr().cast::<c_void>(),
                    std::mem::size_of_val(&buf),
                );
                libc::close(fd);
                let words = usize::try_from(bytes).unwrap_or(0) / std::mem::size_of::<c_ulong>();
                for pair in buf[..words].chunks_exact(2) {
                    match pair[0] {
                        0 => break, // AT_NULL
                        key if key == kind => return pair[1],
                        _ => {}
                    }
                }
            }
            *libc::__errno_location() = libc::ENOENT;
        }
        0
    }

    /// glibc 2.30's `gettid`: the kernel has always had the system call.
    #[unsafe(no_mangle)]
    pub extern "C" fn gettid() -> libc::pid_t {
        // SAFETY: gettid takes no arguments and cannot fail.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };
        libc::pid_t::try_from(tid).unwrap_or(-1)
    }

    /// SDL 2.0.12's `SDL_Metal_DestroyView`. The sdl2 crate's `MetalView`
    /// drop glue links it unconditionally, but webOS 5's LG SDL is 2.0.10,
    /// and Metal views exist only on Apple platforms, so it is never
    /// called. Without it the loader refuses to start Spotifast on a CX.
    #[unsafe(no_mangle)]
    pub extern "C" fn SDL_Metal_DestroyView(_view: *mut c_void) {}
}
