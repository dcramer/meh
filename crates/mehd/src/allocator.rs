use std::ffi::c_char;
use tikv_jemallocator::Jemalloc;

#[global_allocator]
static ALLOCATOR: Jemalloc = Jemalloc;

#[unsafe(export_name = "_rjem_malloc_conf")]
static OPTIONS: Option<&'static c_char> = unsafe {
    c"narenas:4,tcache:false,dirty_decay_ms:1000,muzzy_decay_ms:0,background_thread:true,max_background_threads:1"
        .as_ptr()
        .as_ref()
};
