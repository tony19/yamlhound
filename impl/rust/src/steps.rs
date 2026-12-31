//! Counts the work of loops that would take quadratic time if they were wrong, so
//! that tests can check it without measuring time. Does nothing outside tests.

#[cfg(not(test))]
pub fn add(_count: usize) {}

#[cfg(test)]
thread_local! {
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn add(count: usize) {
    STEPS.set(STEPS.get() + count);
}

/// The steps that `run` takes.
#[cfg(test)]
pub fn count(run: impl FnOnce()) -> usize {
    let before = STEPS.get();
    run();
    STEPS.get() - before
}
