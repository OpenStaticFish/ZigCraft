//! Preserve the small, metadata-only crash report format. Neither panic text
//! nor arbitrary process state is captured. A clean exit never creates a dump.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    sync::Once,
    time::{SystemTime, UNIX_EPOCH},
};
static INSTALLED: Once = Once::new();

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// Rust's stable panic hook provides a source location but no saved PC.
// Capture only the first native return address, without formatting a
// backtrace or writing file paths, symbols, or the panic payload. This is
// always called from the panic hook, never from a signal handler.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_vendor = "apple"))]
#[allow(unsafe_code)]
#[inline(never)]
fn trace_start() -> Option<usize> {
    let mut frames = [std::ptr::null_mut(); 2];
    // SAFETY: libc may write at most two native pointers into this local
    // array. We only read the reported frame and never dereference it.
    let count = unsafe { libc::backtrace(frames.as_mut_ptr(), frames.len() as libc::c_int) };
    // Skip the call to backtrace inside this function.
    (count >= 2 && !frames[1].is_null()).then_some(frames[1] as usize)
}

#[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_vendor = "apple")))]
fn trace_start() -> Option<usize> {
    None
}

fn dump(kind: &str, signal: Option<i32>, time: u64, trace: Option<usize>) -> String {
    let signal = signal.map_or_else(|| "null".into(), |n| n.to_string());
    let trace = trace.map_or_else(|| "null".into(), |pc| format!("{pc:x}"));
    format!(
        "format=zigcraft-minidump-v1\nkind={kind}\npid={}\ntimestamp_unix={time}\nsignal={signal}\nfirst_trace_addr={trace}\npii_policy=metadata-only-no-env-no-argv-no-memory\n",
        std::process::id()
    )
}

pub fn install(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let root = dir.canonicalize()?;
    let mut result = Ok(());
    INSTALLED.call_once(|| {
        #[cfg(unix)]
        {
            result = signals::install(&root);
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let time = timestamp();
            let path = root.join(format!("craftination-{time}-{}.dmp", std::process::id()));
            if let Ok(mut file) = File::create_new(path) {
                let _ = file.write_all(dump("panic", None, time, trace_start()).as_bytes());
            }
            previous(info);
        }));
    });
    result
}

/// All memory for fatal signal handling is prepared before installing any
/// handlers. No allocation, logging, Rust I/O or locking in the signal path.
#[cfg(unix)]
#[allow(unsafe_code)]
mod signals {
    use super::*;
    use std::{
        ffi::CString,
        os::unix::ffi::OsStrExt,
        ptr,
        sync::atomic::{AtomicPtr, Ordering},
    };

    const SIGNALS: [i32; 7] = [
        libc::SIGABRT,
        libc::SIGTERM,
        libc::SIGQUIT,
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
    ];
    struct Reports {
        path: CString,
        records: [String; SIGNALS.len()],
    }
    static REPORTS: AtomicPtr<Reports> = AtomicPtr::new(ptr::null_mut());

    pub(super) fn install(dir: &Path) -> io::Result<()> {
        let time = timestamp();
        let file = dir.join(format!(
            "craftination-signal-{time}-{}.dmp",
            std::process::id()
        ));
        let reports = Box::new(Reports {
            path: CString::new(file.as_os_str().as_bytes())?,
            records: SIGNALS.map(|n| dump("signal", Some(n), time, None)),
        });
        // The OS may signal any live thread until process termination. Keep
        // this immutable table for exactly that lifetime.
        REPORTS.store(Box::into_raw(reports), Ordering::Release);
        // SAFETY: sigaction is a plain C record. The mask and disposition are
        // initialized below, with no userspace restorer or extended fields.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = report as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESETHAND;
        // SAFETY: sa_mask is writable storage owned by action.
        unsafe {
            libc::sigemptyset(&mut action.sa_mask);
        }
        for signal in SIGNALS {
            // SAFETY: report has the single-argument C signal ABI. SA_RESETHAND
            // restores the default disposition before we re-raise the signal.
            if unsafe { libc::sigaction(signal, &action, ptr::null_mut()) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    extern "C" fn report(signal: libc::c_int) {
        // SAFETY: install publishes an immutable, process-lifetime table before
        // the first handler can run. The table is never replaced or reclaimed.
        let reports = unsafe { &*REPORTS.load(Ordering::Acquire) };
        for (&code, bytes) in SIGNALS.iter().zip(&reports.records) {
            if code != signal {
                continue;
            }
            // SAFETY: the path and byte slice live for the process lifetime.
            // open, write and close are async-signal-safe. Exclusive creation
            // prevents truncating an existing report or following a symlink.
            unsafe {
                let fd = libc::open(
                    reports.path.as_ptr(),
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                );
                if fd >= 0 {
                    let _ = libc::write(fd, bytes.as_ptr().cast(), bytes.len());
                    libc::close(fd);
                }
            }
            break;
        }
        // SAFETY: raise and _exit are async-signal-safe. Preserve the original
        // termination status even for externally generated termination signals.
        unsafe {
            if libc::raise(signal) != 0 {
                libc::_exit(128 + signal);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn child_report() {
        let Some(path) = std::env::var_os("ZC_TEST_REPORT_CHILD") else {
            return;
        };
        install(Path::new(&path)).unwrap();
        match std::env::var("ZC_TEST_REPORT_MODE").as_deref() {
            Ok("panic") => panic!("private payload"),
            #[cfg(unix)]
            Ok("signal") => {
                let _ = Command::new("kill")
                    .args(["-TERM", &std::process::id().to_string()])
                    .status();
            }
            _ => {}
        }
    }

    #[test]
    fn isolated_crash_is_metadata_only_and_normal_exit_creates_no_dump() {
        let modes = &[
            "normal",
            "panic",
            #[cfg(unix)]
            "signal",
        ];
        for &mode in modes {
            let dir = tempfile::tempdir().unwrap();
            let result = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::tests::child_report"])
                .env("ZC_TEST_REPORT_CHILD", dir.path())
                .env("ZC_TEST_REPORT_MODE", mode)
                .output()
                .unwrap();
            let entries = fs::read_dir(dir.path())
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(result.status.success(), mode == "normal");
            if mode == "normal" {
                assert!(entries.is_empty());
                continue;
            }
            assert_eq!(entries.len(), 1);
            let report = fs::read_to_string(entries[0].path()).unwrap();
            assert!(report.starts_with("format=zigcraft-minidump-v1\n"));
            assert!(report.contains(&format!("kind={mode}\n")));
            assert!(report.contains("pii_policy=metadata-only-no-env-no-argv-no-memory"));
            assert!(!report.contains("private payload") && !report.contains("ZC_TEST_REPORT"));
            let address = report
                .lines()
                .find_map(|line| line.strip_prefix("first_trace_addr="))
                .unwrap();
            if mode == "panic"
                && cfg!(any(
                    all(target_os = "linux", target_env = "gnu"),
                    target_vendor = "apple"
                ))
            {
                assert_ne!(usize::from_str_radix(address, 16).unwrap(), 0);
            } else {
                assert_eq!(address, "null");
            }
            #[cfg(unix)]
            if mode == "signal" {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(result.status.signal(), Some(libc::SIGTERM));
                assert!(report.contains(&format!("signal={}\n", libc::SIGTERM)));
            }
        }
    }
}
