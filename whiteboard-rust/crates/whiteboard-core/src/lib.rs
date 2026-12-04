pub mod geometry;
pub mod model;
pub mod protocol;
pub mod session;
pub use model::*;
pub use session::*;

pub mod wire {
    include!(concat!(env!("OUT_DIR"), "/ditto.whiteboard.v4.rs"));
}

#[cfg(test)]
mod tests;
