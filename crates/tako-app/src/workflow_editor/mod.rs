//! The workflow editor: one workflow as up to three graphs (one per profile) of stages, groups
//! and edges.
//!
//! [`model`] holds everything the editor knows and every change it can make, with no window and
//! no daemon, so its rules are tested as plain functions; [`fields`] does the same for the
//! fields of what is selected and [`layout`] for where the graph is drawn. [`keys`] is what you can do,
//! [`view`] how the page looks and [`panel`] what it says of what is selected.

pub(crate) mod fields;
pub(crate) mod keys;
pub(crate) mod layout;
pub(crate) mod lists;
pub(crate) mod model;
pub(crate) mod panel;
pub(crate) mod view;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
