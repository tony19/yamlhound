//! Lints files from memory again and again, to compare the ports without the
//! cost of starting and of reading files.
//!
//!     inprocess ROUNDS OPTION... FOLDER...
//!
//! The options are those of the program. Prints one line for each round after
//! the first: time, CPU time, instructions, and allocations with their bytes.
//! CPU time and instructions are only measured on macOS, and 0 elsewhere.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

fn count(size: usize) {
    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(size as u64, Ordering::Relaxed);
}

// SAFETY: everything is passed on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        unsafe { System.realloc(block, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
}

/// CPU time in milliseconds and instructions of this process so far, from
/// macOS's `rusage_info_v4`.
#[cfg(target_os = "macos")]
fn usage() -> (f64, u64) {
    const VERSION: i32 = 4;
    /// The clock of Apple's processors ticks 24 million times a second.
    const TICKS_PER_MS: f64 = 24_000.0;
    let mut info = [0u64; 64];
    // SAFETY: version 4 of the struct is smaller than the buffer, and is made
    // of 64-bit numbers.
    let result = unsafe { proc_pid_rusage(std::process::id() as i32, VERSION, info.as_mut_ptr()) };
    assert_eq!(result, 0);
    let (user, system, instructions) = (info[2], info[3], info[31]);
    ((user + system) as f64 / TICKS_PER_MS, instructions)
}

#[cfg(not(target_os = "macos"))]
fn usage() -> (f64, u64) {
    (0.0, 0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rounds: usize = args[0].parse().expect("the number of rounds");
    let bench = yamlhound::bench::Bench::load(&args[1..]);
    println!("{} files, {} bytes", bench.files(), bench.bytes());
    println!("output  wall_ms   cpu_ms  instructions  allocations  allocated_bytes");
    bench.lint_all();
    for _ in 0..rounds {
        let start = Instant::now();
        let (cpu, instructions) = usage();
        let allocations = ALLOCATIONS.load(Ordering::Relaxed);
        let bytes = BYTES.load(Ordering::Relaxed);
        let output = bench.lint_all();
        let (cpu_end, instructions_end) = usage();
        println!(
            "{output}  {:.3}  {:.3}  {}  {}  {}",
            start.elapsed().as_secs_f64() * 1000.0,
            cpu_end - cpu,
            instructions_end - instructions,
            ALLOCATIONS.load(Ordering::Relaxed) - allocations,
            BYTES.load(Ordering::Relaxed) - bytes,
        );
    }
}
