use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct ApiKeyState {
    key: String,
    last_used: Option<Instant>,
}

/// Tracks independent cooldowns for each API key.
/// Selects the key that has rested longest so multi-key users don't waste time waiting.
#[derive(Debug, Clone)]
pub struct KeyPool {
    keys: Vec<ApiKeyState>,
    cooldown: Duration,
    cursor: usize,
}

impl KeyPool {
    pub fn new(api_keys: Vec<String>, cooldown_secs: f32) -> Self {
        let keys = api_keys
            .into_iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(|key| ApiKeyState {
                key,
                last_used: None,
            })
            .collect();
        let cooldown = Duration::from_secs_f32(cooldown_secs.max(0.0));
        Self {
            keys,
            cooldown,
            cursor: 0,
        }
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn keys_snapshot(&self) -> Vec<String> {
        self.keys.iter().map(|s| s.key.clone()).collect()
    }

    /// Selects the next key that satisfies `allowed(key)`, preferring rested keys.
    pub fn reserve_next_key_filtered<F>(
        &mut self,
        now: Instant,
        mut allowed: F,
    ) -> Option<(usize, String, Duration)>
    where
        F: FnMut(&str) -> bool,
    {
        if self.keys.is_empty() {
            return None;
        }
        let len = self.keys.len();
        let mut best: Option<(usize, Duration)> = None;

        for offset in 0..len {
            let idx = (self.cursor + offset) % len;
            if !allowed(&self.keys[idx].key) {
                continue;
            }
            let wait = Self::wait_for(&self.keys[idx], now, self.cooldown);
            if wait == Duration::ZERO {
                best = Some((idx, Duration::ZERO));
                break;
            }
            if best.map(|(_, bw)| wait < bw).unwrap_or(true) {
                best = Some((idx, wait));
            }
        }

        let (best_idx, best_wait) = best?;
        self.cursor = (best_idx + 1) % len;
        let key = self.keys[best_idx].key.clone();
        self.keys[best_idx].last_used = Some(now + best_wait);
        Some((best_idx + 1, key, best_wait))
    }

    /// Chooses the next key (preferring keys whose cooldown has elapsed, or the oldest-used key)
    /// and returns `(1-based key index, api_key, remaining_wait_duration)`.
    /// Caller should wait `remaining_wait_duration` before issuing the HTTP call.
    pub fn reserve_next_key_at(&mut self, now: Instant) -> Option<(usize, String, Duration)> {
        self.reserve_next_key_filtered(now, |_| true)
    }

    fn wait_for(state: &ApiKeyState, now: Instant, cooldown: Duration) -> Duration {
        let Some(last) = state.last_used else {
            return Duration::ZERO;
        };
        if now < last {
            return (last - now) + cooldown;
        }
        let elapsed = now.duration_since(last);
        if elapsed >= cooldown {
            Duration::ZERO
        } else {
            cooldown - elapsed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_key_cooldown() {
        let mut pool = KeyPool::new(vec!["k1".into()], 7.0);
        let t0 = Instant::now();
        let (idx1, key1, w1) = pool.reserve_next_key_at(t0).unwrap();
        assert_eq!((idx1, key1.as_str(), w1), (1, "k1", Duration::ZERO));

        let t1 = t0 + Duration::from_secs(2);
        let (idx2, _, w2) = pool.reserve_next_key_at(t1).unwrap();
        assert_eq!(idx2, 1);
        assert_eq!(w2, Duration::from_secs(5));
    }

    #[test]
    fn test_multi_key_distributes_without_unnecessary_wait() {
        let mut pool = KeyPool::new(vec!["k1".into(), "k2".into(), "k3".into()], 7.0);
        let t0 = Instant::now();
        let (i1, k1, w1) = pool.reserve_next_key_at(t0).unwrap();
        let (i2, k2, w2) = pool.reserve_next_key_at(t0 + Duration::from_secs(1)).unwrap();
        let (i3, k3, w3) = pool.reserve_next_key_at(t0 + Duration::from_secs(2)).unwrap();

        assert_eq!((i1, k1.as_str(), w1), (1, "k1", Duration::ZERO));
        assert_eq!((i2, k2.as_str(), w2), (2, "k2", Duration::ZERO));
        assert_eq!((i3, k3.as_str(), w3), (3, "k3", Duration::ZERO));

        // At t0 + 5s, k1 was used at t0, so remaining cooldown is only 2s
        let (i4, k4, w4) = pool.reserve_next_key_at(t0 + Duration::from_secs(5)).unwrap();
        assert_eq!((i4, k4.as_str(), w4), (1, "k1", Duration::from_secs(2)));
    }
}
