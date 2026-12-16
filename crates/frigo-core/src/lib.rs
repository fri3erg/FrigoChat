pub mod crypto;
pub mod db;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod media;
pub mod mentions;
pub mod model;
pub mod placeholder;
pub mod secrets;
pub mod sync;
pub mod toast;
pub mod todo_sync;
pub mod todos_page;
pub mod wa;

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
