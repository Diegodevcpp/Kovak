//! Indexed shader ownership for pipeline lookahead. Workers retain their
//! individual claims while scheduling tests membership once per shader key.
use std::collections::HashMap;

pub(super) struct StageClaims {
    entries: Vec<(usize, usize)>,
    counts: Option<HashMap<usize, usize>>,
}

impl StageClaims {
    pub(super) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            counts: None,
        }
    }

    pub(super) fn insert(&mut self, worker: usize, shader: usize) {
        self.entries.push((worker, shader));
        *self
            .counts
            .get_or_insert_with(HashMap::new)
            .entry(shader)
            .or_default() += 1;
    }

    pub(super) fn release(&mut self, worker: usize) {
        let Some(counts) = &mut self.counts else {
            return;
        };
        self.entries.retain(|&(owner, shader)| {
            if owner != worker {
                return true;
            }
            let count = counts.get_mut(&shader).expect("every claim is indexed");
            *count -= 1;
            if *count == 0 {
                counts.remove(&shader);
            }
            false
        });
    }

    #[inline]
    pub(super) fn contains(&self, shader: usize) -> bool {
        self.counts
            .as_ref()
            .is_some_and(|counts| counts.contains_key(&shader))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn small(&self) -> Option<&[(usize, usize)]> {
        (self.entries.len() <= 16).then_some(&self.entries)
    }

    #[cfg(test)]
    pub(super) fn entries(&self) -> &[(usize, usize)] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_owner_leaving_does_not_clear_another_owners_shader() {
        let mut claims = StageClaims::new();
        claims.insert(1, 123);
        claims.insert(2, 123);
        claims.insert(1, 124);
        claims.release(1);
        assert!(claims.contains(123));
        assert!(!claims.contains(124));
        claims.release(1);
        assert!(claims.contains(123));
        claims.release(2);
        assert!(claims.is_empty());
    }

    #[test]
    fn quad_and_normal_shader_keys_have_distinct_lifetimes() {
        let mut claims = StageClaims::new();
        claims.insert(0, 0x100);
        claims.insert(1, 0x101);
        claims.release(0);
        assert!(!claims.contains(0x100));
        assert!(claims.contains(0x101));
    }

    #[test]
    fn randomized_claims_match_the_original_linear_membership() {
        let mut claims = StageClaims::new();
        let mut reference = Vec::new();
        let mut state = 0x1234_efab_2991_1010u64;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let worker = (state as usize >> 8) % 16;
            if state & 3 == 0 {
                reference.retain(|&(owner, _)| owner != worker);
                claims.release(worker);
            } else {
                let key = state as usize % 64;
                reference.push((worker, key));
                claims.insert(worker, key);
            }
            assert_eq!(claims.entries(), reference);
            for key in 0..64 {
                assert_eq!(
                    claims.contains(key),
                    reference.iter().any(|&(_, k)| k == key)
                );
            }
        }
    }
}
