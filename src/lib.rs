//! spoof-player: search and preview music through official platform APIs.
//!
//! The crate is split into small modules so the CLI and the local web UI share
//! the same provider clients:
//!
//! * [`config`] loads `config.toml` and environment overrides.
//! * [`providers`] contains the Spotify and SoundCloud API clients.
//! * [`service`] combines providers into one search/stream facade.
//! * [`web`] serves the local browser UI and JSON API.
//! * [`model`] holds the provider-neutral data types.
//! * [`error`] maps failures to HTTP responses and readable CLI messages.

pub mod config;
pub mod error;
pub mod model;
pub mod providers;
pub mod service;
pub mod web;
