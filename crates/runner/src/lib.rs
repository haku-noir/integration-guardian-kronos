//! 進行役。試験の場所を用意し、製品を呼び、合否を決めて記録する。

pub mod plan;
pub mod same;
pub mod verdict;

/// 3製品。
pub const PRODUCTS: [&str; 3] = ["wmh", "kbp", "acz"];
