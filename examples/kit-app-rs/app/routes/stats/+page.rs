use std::sync::atomic::{AtomicU64, Ordering};
use wingfold_server::prelude::*;

static RENDERS: AtomicU64 = AtomicU64::new(0);

/// Kept 1 second; for 30 more it is served while rendered again in the background.
pub const CACHE: Cache = Cache { max_age: 1, stale_while_revalidate: 30, vary: &[] };

#[derive(Serialize)]
pub struct Data {
    pub renders: u64,
}

pub fn load() -> Data {
    Data { renders: RENDERS.fetch_add(1, Ordering::SeqCst) + 1 }
}
