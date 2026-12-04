//! Platform-specific API clients.
//!
//! Both official clients use public APIs. They never scrape web players,
//! bypass DRM, or download full tracks. Additional no-auth preview providers
//! and a local-file provider are included.

pub mod apple;
pub mod deezer;
pub mod local;
pub mod soundcloud;
pub mod spotify;
