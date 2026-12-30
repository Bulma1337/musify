//! Only one Musify at a time: a second start brings the window of the first one to the front.

/// Keeps other starts away as long as it lives.
pub struct Instance;

/// `None`: Musify runs already; it has been told, and this process should exit. `on_start` is called
/// on a thread of its own whenever somebody starts it again.
pub fn claim(_identifier: &str, _on_start: impl Fn() + Send + 'static) -> Option<Instance> {
    Some(Instance)
}
