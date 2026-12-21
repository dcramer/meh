use libc::{RTLD_DEFAULT, SIGKILL, c_char, c_int, dlsym, kill, pid_t, proc_listpids};
use std::{
    ffi::{CStr, CString},
    mem::{size_of, transmute},
    ptr::null,
    sync::LazyLock,
    thread::sleep,
    time::{Duration, Instant},
};

pub const OF_EVERY_ROOM: &str = "tools.meh.room";
const NOBODYS: &str = "tools.meh.nobody";
const EVERY_PROCESS: u32 = 1;
const LOOKS_UP: &CStr = c"mach-lookup";
const A_NAME: c_int = 2;
const WITHOUT_A_REPORT: c_int = 0x4000_0000;
const ALLOWED: c_int = 0;
const REFUSED: c_int = 1;
const ENDS_WITHIN: Duration = Duration::from_secs(10);
const BETWEEN_LOOKS: Duration = Duration::from_millis(2);
const LOOKS_THAT_FIND_NOTHING: u8 = 2;

type SandboxCheck = unsafe extern "C" fn(pid_t, *const c_char, c_int, ...) -> c_int;

static SANDBOX_CHECK: LazyLock<Option<SandboxCheck>> = LazyLock::new(|| {
    let found = unsafe { dlsym(RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    (!found.is_null()).then(|| unsafe { transmute::<*mut libc::c_void, SandboxCheck>(found) })
});

struct Looks(SandboxCheck);

impl Looks {
    fn new() -> Result<Self, String> {
        let check = SANDBOX_CHECK.ok_or("this macOS can't say what runs in a sandbox")?;
        Ok(Self(check))
    }

    fn may_look_up(&self, pid: pid_t, name: &CStr) -> c_int {
        let how = A_NAME | WITHOUT_A_REPORT;
        unsafe { self.0(pid, LOOKS_UP.as_ptr(), how, name.as_ptr()) }
    }

    fn knows_only_its_own(&self, pid: pid_t, name: &CStr, nobodys: &CStr) -> bool {
        let is_in_any = unsafe { self.0(pid, null(), WITHOUT_A_REPORT) } == REFUSED;
        is_in_any
            && self.may_look_up(pid, name) == ALLOWED
            && self.may_look_up(pid, nobodys) == REFUSED
    }
}

fn every_process() -> Vec<pid_t> {
    const ROOM_FOR_NEW_ONES: usize = 256;
    let long = |amount: usize| c_int::try_from(amount * size_of::<pid_t>()).unwrap_or(c_int::MAX);
    let amount = |bytes: c_int| usize::try_from(bytes).unwrap_or(0) / size_of::<pid_t>();
    let expected = unsafe { proc_listpids(EVERY_PROCESS, 0, std::ptr::null_mut(), 0) };
    let mut all = vec![0; amount(expected) + ROOM_FOR_NEW_ONES];
    let size = long(all.len());
    let read = unsafe { proc_listpids(EVERY_PROCESS, 0, all.as_mut_ptr().cast(), size) };
    all.truncate(amount(read));
    all.retain(|pid| *pid > 0);
    all
}

pub fn knows(pid: u32, name: &str) -> bool {
    let (Ok(looks), Ok(name), Ok(nobodys)) =
        (Looks::new(), CString::new(name), CString::new(NOBODYS))
    else {
        return false;
    };
    looks.knows_only_its_own(pid.cast_signed(), &name, &nobodys)
}

pub fn who_knows(name: &str) -> Result<Vec<u32>, String> {
    let looks = Looks::new()?;
    let of = |name: &str| CString::new(name).map_err(|error| error.to_string());
    let (name, nobodys) = (of(name)?, of(NOBODYS)?);
    let all = every_process().into_iter();
    let its = all.filter(|pid| looks.knows_only_its_own(*pid, &name, &nobodys));
    Ok(its.map(pid_t::cast_unsigned).collect())
}

pub fn end_all(name: &str) -> Result<(), String> {
    let (began, mut found_nothing) = (Instant::now(), 0);
    while found_nothing < LOOKS_THAT_FIND_NOTHING {
        let all = who_knows(name)?;
        found_nothing = if all.is_empty() { found_nothing + 1 } else { 0 };
        for pid in all {
            unsafe { kill(pid.cast_signed(), SIGKILL) };
        }
        if began.elapsed() > ENDS_WITHIN {
            return Err("a sandbox doesn't end".to_owned());
        }
        sleep(BETWEEN_LOOKS);
    }
    Ok(())
}
