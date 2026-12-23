//! 進行役の入口。

use std::env;
use std::process::exit;

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.split_first() {
        Some((command, rest)) if command == "launch" => exit(runner::process::launch(rest)),
        _ => {
            eprintln!("使い方: runner launch <実行ファイル> <引数>...");
            exit(2);
        }
    }
}
