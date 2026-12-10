mod config;
mod hid_ptp;
mod oem_tuning;
mod palm_engine;
mod tray;
mod visualizer;
mod win_hook;

use config::{Config, Preset};
use std::path::PathBuf;
use win_hook::RunOptions;

fn print_help() {
    println!(
        "BLTP-PalmGuard v{} — Precision Touchpad Palm Rejection & OEM Tuner\n\
         Tailored for BetterLife BLTP7853 (124.0 x 84.3 mm) & Windows Precision Touchpads.\n\n\
         USAGE:\n\
           bltp-palmguard [OPTIONS]\n\n\
         OPTIONS:\n\
           --tray                  Run in system tray (default when no mode is given)\n\
           --hide-console          Detach console window immediately (for silent autostart)\n\
           --visualizer            Open the live 124x84mm touchpad visualizer & zone tuner\n\
           --monitor               Print live HID contact & palm-rejection telemetry to console\n\
           --observe-only          Monitor/visualize without installing WH_MOUSE_LL blocking hook\n\
           --preset <name>         Override preset on startup: balanced | strict | gaming\n\
           --config <path>         Path to palmguard.toml\n\
           --status                Show Windows PTP OEM Curtain/SuperCurtain registry status\n\
           --set-win-aap <0..3>    Set live Windows typing sensitivity (0=no OS typing delay, 3=max)\n\
           --apply-oem-tuning      Write HKLM PrecisionTouchPad SuperCurtain/Curtain tuning (Admin)\n\
           --revert-oem-tuning     Remove HKLM PrecisionTouchPad tuning keys (Admin)\n\
           -h, --help              Show this help\n\n\
         GLOBAL HOTKEY:\n\
           Ctrl + Alt + Shift + P  Instantly pause / resume palm rejection\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut config_path: Option<PathBuf> = None;
    let mut show_visualizer = false;
    let mut monitor_console = false;
    let mut observe_only = false;
    let mut hide_console = false;
    let mut preset_override: Option<Preset> = None;
    let mut do_status = false;
    let mut do_apply_oem = false;
    let mut do_revert_oem = false;
    let mut set_win_aap: Option<u32> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print_help();
                return;
            }
            "--tray" => {}
            "--hide-console" => hide_console = true,
            "--visualizer" | "--viz" => show_visualizer = true,
            "--monitor" => monitor_console = true,
            "--observe-only" => observe_only = true,
            "--status" => do_status = true,
            "--apply-oem-tuning" => do_apply_oem = true,
            "--revert-oem-tuning" => do_revert_oem = true,
            "--set-win-aap" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    set_win_aap = Some(v);
                    i += 1;
                } else {
                    eprintln!("Expected integer 0..3 after --set-win-aap");
                    std::process::exit(1);
                }
            }
            "--config" => {
                if let Some(p) = args.get(i + 1) {
                    config_path = Some(PathBuf::from(p));
                    i += 1;
                }
            }
            "--preset" => {
                if let Some(p) = args.get(i + 1) {
                    preset_override = match p.to_ascii_lowercase().as_str() {
                        "balanced" => Some(Preset::Balanced),
                        "strict" => Some(Preset::Strict),
                        "gaming" => Some(Preset::Gaming),
                        _ => {
                            eprintln!("Unknown preset '{p}'. Expected: balanced | strict | gaming");
                            std::process::exit(1);
                        }
                    };
                    i += 1;
                }
            }
            other => {
                eprintln!("Unknown argument: {other}\nRun with --help for usage.");
                std::process::exit(1);
            }
        }
        i += 1;
    }

    let cfg_path = config_path.unwrap_or_else(Config::default_path);

    if let Some(preset) = preset_override {
        let mut cfg = Config::load_or_create(&cfg_path);
        cfg.apply_preset(preset);
        let _ = cfg.save(&cfg_path);
    }

    if do_status {
        let cfg = Config::load_or_create(&cfg_path);
        println!("Detected Windows Precision Touchpads:");
        let pads = hid_ptp::enumerate_touchpads(cfg.fallback_width_mm, cfg.fallback_height_mm);
        if pads.is_empty() {
            println!("  (None found via Raw Input)");
        } else {
            for tp in &pads {
                let (w, h) = tp.dimensions_mm();
                println!("  * {} ({:.1} x {:.1} mm)", tp.summary(), w, h);
            }
        }
        println!();
        println!("{}", oem_tuning::status_report());
        println!("Config path: {}", cfg_path.display());
        return;
    }

    if let Some(level) = set_win_aap {
        match oem_tuning::set_windows_aap_sensitivity(level) {
            Ok(()) => {
                println!(
                    "Set Windows live touchpad sensitivity to {} ({})",
                    level,
                    oem_tuning::aap_level_label(level)
                );
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if do_apply_oem {
        let cfg = Config::load_or_create(&cfg_path);
        match oem_tuning::apply_oem_tuning(&cfg.oem_ptp, cfg.typing.enabled) {
            Ok(()) => {
                println!("Applied Windows Precision Touchpad OEM Curtain & SuperCurtain tuning!");
                println!("{}", oem_tuning::status_report());
                println!("Note: Sign out and back in (or reboot) for Windows PTP to reload HKLM curtain geometry.");
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if do_revert_oem {
        match oem_tuning::revert_oem_tuning() {
            Ok(()) => {
                println!("Reverted HKLM PrecisionTouchPad tuning keys to Windows defaults.");
                println!("Note: Sign out and back in (or reboot) to apply.");
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if hide_console && !monitor_console {
        unsafe {
            windows_sys::Win32::System::Console::FreeConsole();
        }
    }

    let opts = RunOptions {
        config_path: cfg_path,
        show_visualizer,
        monitor_console,
        enable_hook: !observe_only,
        enable_tray: !monitor_console || show_visualizer,
    };

    if let Err(e) = win_hook::run_event_loop(opts) {
        eprintln!("Fatal error: {e}");
        std::process::exit(1);
    }
}
