//! 進行役。試験の場所を用意し、製品を呼び、合否を決めて記録する。

pub mod actor;
pub mod acz;
pub mod acz_crowd;
pub mod acz_products;
pub mod adoption;
pub mod busy;
pub mod calls;
pub mod copies;
pub mod crowd;
pub mod current;
pub mod desk;
pub mod fake;
pub mod filtered;
pub mod gate;
pub mod hidden;
pub mod http;
pub mod init;
pub mod marks;
pub mod materials;
pub mod order;
pub mod outage;
pub mod person_only;
pub mod place;
pub mod plan;
pub mod process;
pub mod redact;
pub mod refusal;
pub mod report;
pub mod restore;
pub mod round;
pub mod same;
pub mod scenario;
pub mod scenarios;
pub mod sends;
pub mod settings;
pub mod suite;
pub mod told;
pub mod trial;
pub mod ulid;
pub mod untouched;
pub mod verdict;
pub mod versions;
pub mod visibility;
pub mod wmh;

/// 3製品。
pub const PRODUCTS: [&str; 3] = ["wmh", "kbp", "acz"];
