//! Opens links and folders with the desktop.
//!
//! Other platforms use the `open` crate. Windows uses `ShellExecuteW` because
//! the crate's PowerShell launcher can be unavailable (#107), while
//! `cmd /c start` expands percent-encoded URL segments as environment
//! variables.

use std::ffi::OsStr;
use std::io;

/// Opens a URL in the TV's browser. A webOS TV has no desktop opener; the
/// system's application manager launches the browser, through
/// `luna-send-pub`, the bus client an unprivileged app may run. Spotify's
/// sign-in page then redirects back to 127.0.0.1, which is this TV, where
/// the sign-in listener waits.
#[cfg(target_vendor = "webos")]
pub fn open(target: impl AsRef<OsStr>) -> io::Result<()> {
    let target = target.as_ref().to_string_lossy();
    if !target.starts_with("https://") && !target.starts_with("http://") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only web links open on a TV",
        ));
    }
    // Sign-in through another computer's browser (webos/deploy.sh signin):
    // the link goes to a private file for it, and the TV's browser, which
    // Spotify's login page does not work in on webOS 5, stays closed.
    if let Some(file) = std::env::var_os("SPOTIFAST_TV_OPEN_ELSEWHERE") {
        let link = target.into_owned();
        // Off the caller's thread, which may be the UI's.
        std::thread::spawn(move || {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let written = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&file)
                .and_then(|mut out| out.write_all(link.as_bytes()));
            if let Err(error) = written {
                log::warn!("could not hand a link to the other computer: {error}");
            }
        });
        return Ok(());
    }
    let request = serde_json::json!({
        "id": "com.webos.app.browser",
        "params": { "target": target },
    });
    let mut child = std::process::Command::new("luna-send-pub")
        .args(["-n", "1", "luna://com.webos.applicationManager/launch"])
        .arg(request.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Reaped off the caller's thread: the launch can take a moment.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opens a URL or a path in whatever the desktop uses for it.
#[cfg(all(not(windows), not(target_vendor = "webos")))]
pub fn open(target: impl AsRef<OsStr>) -> io::Result<()> {
    open::that(target.as_ref())
}

/// Opens a URL or a path in whatever the desktop uses for it.
#[cfg(windows)]
pub fn open(target: impl AsRef<OsStr>) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    // Shell extensions may require COM. Keep an existing apartment mode if
    // the worker thread was already initialized.
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };

    let file = wide(target.as_ref());
    let verb = wide(OsStr::new("open"));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Anything above 32 opened. At or below it the value is one of the
    // old SE_ERR_ codes, which the thread's last error carries too.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
