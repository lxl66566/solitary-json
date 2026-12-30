//! Process-seeded hasher for map indexing.

use core::hash::BuildHasher;
use std::sync::OnceLock;

use foldhash::{SharedSeed, fast::FoldHasher};

struct ProcessSeeds {
    per_hasher: u64,
    shared: SharedSeed,
}

fn process_seeds() -> &'static ProcessSeeds {
    static SEEDS: OnceLock<ProcessSeeds> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let random = std::collections::hash_map::RandomState::new();
        ProcessSeeds {
            per_hasher: random.hash_one(0_u64),
            shared: SharedSeed::from_u64(random.hash_one(1_u64)),
        }
    })
}

/// Zero-sized [`BuildHasher`] for [`Map`](crate::Map)'s hash-indexed representation.
///
/// Hashing uses foldhash over seeds drawn once per process from
/// [`std::collections::hash_map::RandomState`]: the seed lives in static
/// storage, so maps stay compact while different processes hash independently
/// and precomputed collision sets do not transfer across processes. This is a
/// non-cryptographic hash; adversarial inputs that can probe hash timing are
/// outside its threat model.
#[derive(Clone, Copy, Debug, Default)]
pub struct MapBuildHasher;

impl BuildHasher for MapBuildHasher {
    type Hasher = FoldHasher<'static>;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        let seeds = process_seeds();
        FoldHasher::with_seed(seeds.per_hasher, &seeds.shared)
    }
}
