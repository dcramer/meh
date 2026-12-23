use libc::{
    PROC_PIDLISTFDS, PROX_FDTYPE_SOCKET, c_int, pid_t, proc_fdinfo, proc_pidfdinfo, proc_pidinfo,
};
use std::{
    mem::{MaybeUninit, size_of},
    ptr::null_mut,
};

const ABOUT_A_SOCKET: c_int = 3;
const OVER_TCP: c_int = 2;
const LISTENS: c_int = 1;

#[repr(C)]
struct Socket {
    _file: [u64; 32],
    kind: c_int,
    _reserved: u32,
    _foreign_port: c_int,
    port: c_int,
    _addresses: [u32; 18],
    state: c_int,
    _rest: [u32; 111],
}

const _: () = assert!(size_of::<Socket>() == 792);

fn bytes<T>(amount: usize) -> c_int {
    c_int::try_from(amount * size_of::<T>()).unwrap_or(c_int::MAX)
}

fn open_in(id: pid_t) -> Vec<proc_fdinfo> {
    const ROOM_FOR_NEW_ONES: usize = 32;
    let amount = |bytes: c_int| usize::try_from(bytes).unwrap_or(0) / size_of::<proc_fdinfo>();
    let expected = unsafe { proc_pidinfo(id, PROC_PIDLISTFDS, 0, null_mut(), 0) };
    let mut all = Vec::<proc_fdinfo>::with_capacity(amount(expected) + ROOM_FOR_NEW_ONES);
    let (size, to) = (bytes::<proc_fdinfo>(all.capacity()), all.as_mut_ptr());
    let read = unsafe { proc_pidinfo(id, PROC_PIDLISTFDS, 0, to.cast(), size) };
    unsafe { all.set_len(amount(read)) };
    all
}

fn socket(id: pid_t, number: c_int) -> Option<Socket> {
    let mut its = MaybeUninit::<Socket>::uninit();
    let (size, to) = (bytes::<Socket>(1), its.as_mut_ptr());
    let read = unsafe { proc_pidfdinfo(id, number, ABOUT_A_SOCKET, to.cast(), size) };
    (read == size).then(|| unsafe { its.assume_init() })
}

pub fn listened_on_by(id: u32) -> impl Iterator<Item = u16> {
    let id = id.cast_signed();
    let sockets = open_in(id)
        .into_iter()
        .filter(|open| open.proc_fdtype.cast_signed() == PROX_FDTYPE_SOCKET)
        .filter_map(move |open| socket(id, open.proc_fd));
    let listening = sockets.filter(|its| its.kind == OVER_TCP && its.state == LISTENS);
    listening.filter_map(|its| Some(u16::from_be(u16::try_from(its.port).ok()?)))
}
