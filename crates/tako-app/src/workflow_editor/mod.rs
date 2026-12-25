//! The workflow editor: one workflow as up to three graphs (one per profile) of stages, groups
//! and edges.
//!
//! [`model`] holds everything the editor knows and every change it can make, with no window and
//! no daemon, so its rules are tested as plain functions; [`fields`] does the same for the
//! inspector's fields and [`layout`] for where the graph is drawn. [`keys`] is what you can do
//! and [`view`] how it looks.

pub(crate) mod fields;
pub(crate) mod keys;
pub(crate) mod layout;
pub(crate) mod lists;
pub(crate) mod model;
pub(crate) mod view;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
