//! Shared helpers compiled into each integration test crate.
//!
//! Cargo builds every `tests/*.rs` file as a separate crate, so helpers shared
//! across test files live in this module. Not every test crate calls every
//! helper.

#![allow(dead_code)]

#[derive(Clone)]
pub struct Lcg {
    state: u64,
}

impl Lcg {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    pub fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0);
        ((self.next() >> 33) as usize) % bound
    }

    pub fn digit(&mut self, bound: usize) -> u8 {
        u8::try_from(self.below(bound)).expect("digit offset fits in u8")
    }

    pub fn chance(&mut self, denominator: usize) -> bool {
        self.below(denominator) == 0
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

pub fn low_u32(value: u64) -> u32 {
    u32::try_from(value & u64::from(u32::MAX)).expect("masked to 32 bits")
}

pub fn mutate_document(rng: &mut Lcg, base: &str) -> String {
    const BAD_CHARS: &[char] = &[
        ',', ':', '[', ']', '{', '}', '"', '\\', '\'', '\u{0}', '\n', '\t', '#', '/', '\u{feff}',
        '\u{00a0}', '-', '+', '.',
    ];
    const SUFFIXES: &[&str] = &[
        "x", ",", "]", "}", "//", "/*", " extra", "\u{feff}", "\u{00a0}", "\u{1}", ":", "\"", "-0",
    ];
    const WHITESPACE: &[char] = &[' ', '\n', '\t', '\r'];
    let mut chars: Vec<char> = base.chars().collect();
    match rng.below(5) {
        0 => {
            if !chars.is_empty() {
                let index = rng.below(chars.len());
                chars.remove(index);
            }
        },
        1 => {
            if !chars.is_empty() {
                let index = rng.below(chars.len());
                chars[index] = *rng.pick(BAD_CHARS);
            }
        },
        2 => {
            if !chars.is_empty() {
                let len = rng.below(chars.len());
                chars.truncate(len);
            }
        },
        3 => {
            let suffix = *rng.pick(SUFFIXES);
            chars.extend(suffix.chars());
        },
        _ => {
            if !chars.is_empty() {
                let index = rng.below(chars.len());
                chars.insert(index, *rng.pick(WHITESPACE));
            }
        },
    }
    chars.into_iter().collect()
}

// Recursive DOM operations fit a 2 MiB debug stack on Linux toolchains. MSVC
// debug frames are larger and the serde serialization path at `MAX_DEPTH`
// overflows 2 MiB there, so Windows debug workers get extra headroom.
#[cfg(all(windows, debug_assertions))]
const WORKER_STACK: usize = 4 * 1024 * 1024;

#[cfg(not(all(windows, debug_assertions)))]
const WORKER_STACK: usize = 2 * 1024 * 1024;

pub fn on_worker<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(WORKER_STACK)
        .spawn(f)
        .expect("spawn worker")
        .join()
        .expect("worker panicked or overflowed")
}
