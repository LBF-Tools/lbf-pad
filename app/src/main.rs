// SPDX-License-Identifier: MIT
//! LBF Pad — fast, private text editor for Windows.
#![windows_subsystem = "windows"]

mod doc;
mod gui;
mod languages;
mod print;
mod rich;
mod style;

use lbf_core::{AppPaths, CommonSettings, ToolInfo, settings as cfg, single_instance};
use std::path::PathBuf;

pub const TOOL: ToolInfo = ToolInfo { id: "pad", name: "LBF Pad", version: env!("CARGO_PKG_VERSION") };
pub const WINDOW_CLASS: &str = "LBF.Pad.Main";
const FTL: &[(&str, &str)] = &[("en", include_str!("../i18n/en/lbfpad.ftl")), ("fa", include_str!("../i18n/fa/lbfpad.ftl"))];

fn absolutize(args: &[String]) -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    args.iter().filter(|a| !a.starts_with("--")).map(|a| if PathBuf::from(a).is_absolute() { a.clone() } else { cwd.join(a).display().to_string() }).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = AppPaths::new(TOOL.id);
    let mut common: CommonSettings = cfg::load(&paths.common_file);
    if let Ok(l) = std::env::var("LBF_LANG") {
        common.language = Some(l);
    }
    match std::env::var("LBF_THEME").as_deref() {
        Ok("dark") => common.theme = lbf_core::ThemePref::Dark,
        Ok("light") => common.theme = lbf_core::ThemePref::Light,
        _ => {}
    }
    lbf_i18n::init(FTL, common.language.as_deref());
    lbf_core::crash::install(TOOL, &paths);
    // `--print` (default printer), `--print-to <printer>`, `--print-output <file>`: print the files and exit.
    let mut job: Option<gui::PrintJob> = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--print" => {
                job.get_or_insert_default();
            }
            "--print-to" => job.get_or_insert_default().printer = it.next().cloned(),
            "--print-output" => job.get_or_insert_default().output = it.next().map(PathBuf::from),
            _ => rest.push(a.clone()),
        }
    }
    let files = absolutize(&rest);
    let instance = single_instance::SingleInstance::acquire(TOOL.id);
    if job.is_none() && !instance.is_primary() && single_instance::forward_to_primary(WINDOW_CLASS, &files) {
        return;
    }
    let _com = lbf_win::com::ComGuard::sta();
    lbf_ui::init(common.theme);
    let no_session = job.is_some() || args.iter().any(|a| a == "--no-session");
    gui::run(paths, common, files, no_session, job);
}
