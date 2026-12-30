use libc::{RTLD_DEFAULT, SIGKILL, c_char, c_int, dlsym, kill, pid_t, proc_listpids};
use std::{
    ffi::{CStr, CString},
    mem::{size_of, transmute},
    ptr::null,
    sync::LazyLock,
    thread::sleep,
    time::{Duration, Instant},
};

pub const SANDBOX_TAG_PREFIX: &str = "tools.meh.room";
const SENTINEL_DENIED_TAG: &str = "tools.meh.nobody";
const PROC_ALL_PIDS: u32 = 1;
const MACH_LOOKUP_OP: &CStr = c"mach-lookup";
const SANDBOX_FILTER_GLOBAL_NAME: c_int = 2;
const SANDBOX_CHECK_NO_REPORT: c_int = 0x4000_0000;
const SANDBOX_ALLOWED: c_int = 0;
const SANDBOX_DENIED: c_int = 1;
const KILL_TIMEOUT: Duration = Duration::from_secs(10);
const KILL_POLL_INTERVAL: Duration = Duration::from_millis(2);
const REQUIRED_EMPTY_SCANS: u8 = 2;

type SandboxCheck = unsafe extern "C" fn(pid_t, *const c_char, c_int, ...) -> c_int;

static SANDBOX_CHECK: LazyLock<Option<SandboxCheck>> = LazyLock::new(|| {
    let symbol = unsafe { dlsym(RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    (!symbol.is_null()).then(|| unsafe { transmute::<*mut libc::c_void, SandboxCheck>(symbol) })
});

struct SandboxChecker(SandboxCheck);

impl SandboxChecker {
    fn new() -> Result<Self, String> {
        let check = SANDBOX_CHECK.ok_or("this macOS can't say what runs in a sandbox")?;
        Ok(Self(check))
    }

    fn check_mach_lookup(&self, pid: pid_t, tag: &CStr) -> c_int {
        let filter = SANDBOX_FILTER_GLOBAL_NAME | SANDBOX_CHECK_NO_REPORT;
        unsafe { self.0(pid, MACH_LOOKUP_OP.as_ptr(), filter, tag.as_ptr()) }
    }

    fn matches_sandbox_tag(&self, pid: pid_t, tag: &CStr, sentinel: &CStr) -> bool {
        let is_sandboxed =
            unsafe { self.0(pid, null(), SANDBOX_CHECK_NO_REPORT) } == SANDBOX_DENIED;
        is_sandboxed
            && self.check_mach_lookup(pid, tag) == SANDBOX_ALLOWED
            && self.check_mach_lookup(pid, sentinel) == SANDBOX_DENIED
    }
}

fn list_all_pids() -> Vec<pid_t> {
    const EXTRA_PID_SLOTS: usize = 256;
    let to_bytes = |count: usize| c_int::try_from(count * size_of::<pid_t>()).unwrap_or(c_int::MAX);
    let to_count = |bytes: c_int| usize::try_from(bytes).unwrap_or(0) / size_of::<pid_t>();
    let expected = unsafe { proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
    let mut pids = vec![0; to_count(expected) + EXTRA_PID_SLOTS];
    let size = to_bytes(pids.len());
    let read = unsafe { proc_listpids(PROC_ALL_PIDS, 0, pids.as_mut_ptr().cast(), size) };
    pids.truncate(to_count(read));
    pids.retain(|pid| *pid > 0);
    pids
}

pub fn pid_has_tag(pid: u32, tag: &str) -> bool {
    let (Ok(checker), Ok(tag), Ok(sentinel)) = (
        SandboxChecker::new(),
        CString::new(tag),
        CString::new(SENTINEL_DENIED_TAG),
    ) else {
        return false;
    };
    checker.matches_sandbox_tag(pid.cast_signed(), &tag, &sentinel)
}

pub fn pids_with_tag(tag: &str) -> Result<Vec<u32>, String> {
    let checker = SandboxChecker::new()?;
    let to_cstr = |s: &str| CString::new(s).map_err(|error| error.to_string());
    let (tag, sentinel) = (to_cstr(tag)?, to_cstr(SENTINEL_DENIED_TAG)?);
    let all = list_all_pids().into_iter();
    let matched = all.filter(|pid| checker.matches_sandbox_tag(*pid, &tag, &sentinel));
    Ok(matched.map(pid_t::cast_unsigned).collect())
}

pub fn kill_all_with_tag(tag: &str) -> Result<(), String> {
    let (start, mut empty_scans) = (Instant::now(), 0);
    while empty_scans < REQUIRED_EMPTY_SCANS {
        let pids = pids_with_tag(tag)?;
        empty_scans = if pids.is_empty() { empty_scans + 1 } else { 0 };
        for pid in pids {
            unsafe { kill(pid.cast_signed(), SIGKILL) };
        }
        if start.elapsed() > KILL_TIMEOUT {
            return Err("a sandbox doesn't end".to_owned());
        }
        sleep(KILL_POLL_INTERVAL);
    }
    Ok(())
}
