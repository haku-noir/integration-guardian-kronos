//! 製品の返事と、呼ぶ側の入力を、製品間の約束に照らす。
//!
//! 照合（[`Contract::check`]）は、ファイルやプロセスに触れない。約束のフォルダを読むのは [`load`] だけ。

mod check;
mod load;
mod reference;
mod shape;

pub use check::{Contract, Exchange, Kind, Report, Violation, option};
pub use load::load;
