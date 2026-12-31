//! Keeps the memory the app was given close to what it uses.
//!
//! glibc gives threads their own heaps, up to eight a core, and each keeps
//! what its busiest moment needed. The app has dozens of mostly idle threads,
//! so most of that memory was empty. Few heaps, large buffers handed back
//! when freed, and a trim once a minute return it to the system.

/// Applies the limits. Call it before the first thread starts.
pub fn limit() {
    // librespot starts a runtime with a worker per core for each player,
    // which only waits for the network and the audio file.
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        // SAFETY: no other thread runs yet, so none reads the environment.
        unsafe { std::env::set_var("TOKIO_WORKER_THREADS", "2") };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: these only set the allocator's own limits.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 512 * 1024);
    }
}

/// Hands unused memory back once a minute, off the UI thread.
pub fn keep_trimmed() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let started = std::thread::Builder::new()
            .name("spotifast-memory".into())
            .stack_size(64 * 1024)
            .spawn(|| {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    // SAFETY: glibc locks each heap while it trims it.
                    unsafe { libc::malloc_trim(0) };
                }
            });
        if let Err(error) = started {
            log::warn!("memory is not trimmed: {error}");
        }
    }
}
