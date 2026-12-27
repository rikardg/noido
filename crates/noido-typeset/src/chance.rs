//! Random numbers for tests: the same ones on every run.

use std::ops::Range;

pub(crate) struct Lcg(pub(crate) u64);

impl Lcg {
    /// One of a run of cases: each has its own numbers.
    pub(crate) fn of_seed(seed: u64) -> Self {
        let mut rng = Lcg(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        rng.below(2);
        rng
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n
    }

    /// True once in `n` times.
    pub(crate) fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub(crate) fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// `usual`, or those of `NOIDO_SEEDS=0..5000`, to try more by hand.
pub(crate) fn seeds(usual: Range<u64>) -> Range<u64> {
    std::env::var("NOIDO_SEEDS").map_or(usual, |seeds| {
        let (from, to) = seeds.split_once("..").expect("a range, as 0..5000");
        from.parse().unwrap()..to.parse().unwrap()
    })
}
