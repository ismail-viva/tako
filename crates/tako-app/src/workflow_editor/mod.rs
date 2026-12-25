//! The workflow editor: one workflow as up to three graphs (one per profile) of stages, groups
//! and edges.
//!
//! [`model`] holds everything the editor knows and every change it can make, with no window and
//! no daemon, so its rules are tested as plain functions.

pub(crate) mod model;
