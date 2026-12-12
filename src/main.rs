#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod advanced_window;
mod audio;
mod d2d_ui;
mod dsp;
mod haptics;
mod hud;
mod main_window;
mod stage;
mod state;

use std::sync::Arc;

use windows::core::w;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

use crate::audio::audio_loopback_thread;
use crate::d2d_ui::enable_dpi_awareness;
use crate::haptics::controller_io_thread;
use crate::main_window::run_main_window;
use crate::state::{default_config_path, AppContext};

fn main() {
    enable_dpi_awareness();
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("yisal.XboxAudioRumbleStudio.rs"));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let ctx = AppContext::new(default_config_path());
    ctx.load_settings();
    ctx.push_log("就绪: 按手柄 LB + RB 两个键可随时开启或关闭震动。");

    let ctx_pad = Arc::clone(&ctx);
    let pad_handle = std::thread::spawn(move || controller_io_thread(ctx_pad));

    let ctx_audio = Arc::clone(&ctx);
    let audio_handle = std::thread::spawn(move || audio_loopback_thread(ctx_audio));

    let _ = run_main_window(Arc::clone(&ctx));

    ctx.request_stop();
    let _ = pad_handle.join();
    let _ = audio_handle.join();

    unsafe {
        CoUninitialize();
    }
}
