#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(non_snake_case)]
#![windows_subsystem = "console"]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::{Console, Environment};

fn app_main() -> i32 {
    let raw_args: Vec<String> = Environment::args().into_iter().skip(1).collect();
    match dotrs_nes_core::run_cli(&raw_args) {
        Ok(()) => 0,
        Err(err) => {
            Console::write_error_line(&format!("エラー: {err}"));
            1
        }
    }
}

dotrs::entry!(app_main);
