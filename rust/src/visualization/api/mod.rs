// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Routes of the REST interface, one module per subject
//!
//! Each module gives its routes together with their part of the OpenAPI document.

pub mod action;
pub mod computing;
pub mod get;
pub mod graph;
pub mod panel;
pub mod post;
pub mod system;
pub mod test;
pub use action::*;
pub use computing::*;
pub use get::config::*;
pub use get::thermal::*;
pub use post::test::*;
pub use system::*;
pub use test::*;
