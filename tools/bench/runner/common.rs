// Shared by the Rust runners. args: <list file> <time|rss|heap|out> <meta 0|1> [out dir]
use std::hint::black_box;
use std::time::Instant;

extern "C" {
    fn dlsym(handle: *mut u8, name: *const u8) -> *mut u8;
}

/// A function of heapshim.so; glibc takes a null handle as `RTLD_DEFAULT`.
fn shim<T: Copy>(name: &str) -> T {
    let p = unsafe { dlsym(std::ptr::null_mut(), name.as_ptr()) };
    assert!(!p.is_null(), "heapshim.so is not preloaded");
    unsafe { std::mem::transmute_copy(&p) }
}

pub struct Args {
    pub mode: String,
    #[allow(dead_code)] // only this crate and upstream can switch metadata
    pub meta: bool,
    list: String,
    out: String,
}

pub fn args() -> Args {
    let a: Vec<String> = std::env::args().collect();
    Args {
        list: a[1].clone(),
        mode: a[2].clone(),
        meta: a[3] == "1",
        out: a.get(4).cloned().unwrap_or_default(),
    }
}

/// `call` extracts one page: whether it gave text, and the text (used by `out` only).
pub fn run(args: &Args, mut call: impl FnMut(&[u8]) -> (bool, String)) {
    let list = std::fs::read_to_string(&args.list).unwrap();
    for (i, path) in list.lines().enumerate() {
        let data = std::fs::read(path).unwrap();
        match args.mode.as_str() {
            "time" => {
                let mut ns = Vec::new();
                let mut ok = false;
                for _ in 0..5 {
                    let start = Instant::now();
                    let r = black_box(call(&data));
                    ns.push(start.elapsed().as_nanos());
                    ok = r.0;
                }
                ns.sort();
                println!("{i}\t{}\t{}", ns[2], ok as u8);
            }
            "heap" => {
                shim::<extern "C" fn()>("hs_reset\0")();
                let r = black_box(call(&data));
                let peak = shim::<extern "C" fn() -> i64>("hs_peak\0")();
                let count = shim::<extern "C" fn() -> i64>("hs_count\0")();
                println!("{i}\t{peak}\t{count}\t{}", r.0 as u8);
            }
            "rss" => {
                black_box(call(&data));
            }
            _ => std::fs::write(format!("{}/{i}.txt", args.out), call(&data).1).unwrap(),
        }
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let hwm = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    println!("RSS\t{}", hwm.split_whitespace().nth(1).unwrap());
}
