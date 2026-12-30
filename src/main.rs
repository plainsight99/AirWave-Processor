//! AirWave Processor: an FM/HD/streaming broadcast audio processor.
//!
//! A native desktop program: Rust compiled to machine code, drawn with egui on the GPU, audio
//! through the system's own audio layer (CoreAudio, WASAPI, ALSA). No web view, no runtime.
//!
//! - [`ui`]: the screen. [`audio`]: devices, network streams, one engine per station.
//! - [`dsp`]: the processing. [`mpx`]: the FM composite. [`params`]: settings and presets.
//! - [`meters`]: values the audio thread shares with the screen. [`mic`]: macOS permission.
//! - [`aes67`], [`mpx_transport`], [`watermark`]: self-contained, reusable modules.

// A release build on Windows is a window program: no console window opens behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod aes67;
mod audio;
mod dsp;
mod meters;
mod mic;
mod mpx;
mod mpx_transport;
mod params;
mod ui;
mod watermark;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("AirWave Processor {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let screenshot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();

    if let Some(out) = args.iter().position(|a| a == "--write-icon").and_then(|i| args.get(i + 1)) {
        if let Err(e) = icon().save(out) {
            eprintln!("could not write the icon: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    // On macOS, run as our own process so the microphone question is asked for this app
    // (otherwise macOS quietly hands over silence). Screenshots never need the microphone.
    if screenshot.is_none() {
        if let Some(code) = mic::relaunch_as_own_app() {
            std::process::exit(code);
        }
    }
    if args.iter().any(|a| a == "--probe-input") {
        probe_input();
        return Ok(());
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("AirWave Processor")
        .with_inner_size([1400.0, 860.0])
        .with_min_inner_size([1150.0, 720.0]);
    // Windows and Linux take the window and taskbar icon from the program; macOS takes it
    // from the app bundle.
    if !cfg!(target_os = "macos") {
        let small = image::imageops::resize(&icon(), 256, 256, image::imageops::FilterType::Triangle);
        viewport = viewport.with_icon(eframe::egui::IconData { rgba: small.into_raw(), width: 256, height: 256 });
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "AirWave Processor",
        options,
        Box::new(move |cc| {
            ui::style(&cc.egui_ctx);
            Ok(Box::new(ui::ProcessorApp::new(screenshot, page)))
        }),
    )
}

const USAGE: &str = "\
AirWave Processor: FM/HD/streaming broadcast audio processor

Usage: airwave-processor [options]

With no options the program opens its window.

  --screenshot FILE.png   Open without audio devices, save a picture of the window, and exit
  --page NAME[:N]         With --screenshot: the menu to show (start of its name, such as
                          \"audio\" or \"multiband\"), and optionally which of its pages (0 = first)
  --probe-input [FILE]    Report what the default audio input delivers (and write it to FILE)
  --write-icon FILE.png   Write the app icon as a 1024 px picture (used by the installers)
  -V, --version           Print the version
  -h, --help              Print this help";

/// Diagnostic: ask for the microphone, then report what the default input delivers.
/// Writes its report to the file given after --probe-input (or prints it).
fn probe_input() {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let out_path = std::env::args().skip_while(|a| a != "--probe-input").nth(1);
    let mut report = String::new();
    let mut say = |s: String| {
        println!("{s}");
        report.push_str(&s);
        report.push('\n');
    };
    say(format!("running as its own process: {}", std::env::var_os("AIRWAVE_OWN_PROCESS").is_some()));
    say(format!("microphone permission: {:?}", mic::status()));
    if mic::status() == mic::MicStatus::NotAsked {
        mic::request();
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if mic::status() != mic::MicStatus::NotAsked {
                break;
            }
        }
        say(format!("after asking: {:?}", mic::status()));
    }
    let host = cpal::default_host();
    if let Some(dev) = host.default_input_device() {
        let cfg = dev.default_input_config().unwrap();
        let peak = std::sync::Arc::new(std::sync::Mutex::new(0.0f32));
        let p2 = peak.clone();
        let s = dev
            .build_input_stream::<f32, _, _>(
                cfg.config(),
                move |d: &[f32], _| {
                    let mut g = p2.lock().unwrap();
                    for x in d {
                        *g = g.max(x.abs());
                    }
                },
                |e| eprintln!("error {e}"),
                None,
            )
            .unwrap();
        s.play().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let pk = *peak.lock().unwrap();
        say(format!("{}: peak {:.6}", audio::dev_name(&dev), pk));
    } else {
        say("no input device".into());
    }
    // the same through a station: device input, no output device (meters only)
    let mut cfg = params::StationConfig::default();
    cfg.source = "device".into();
    cfg.fm_output_device = Some(audio::NO_DEVICE.into());
    let shared = audio::StationShared::new(cfg.clone());
    match audio::start_station(shared.clone(), &cfg) {
        Ok(r) => {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            let m = &shared.meters;
            say(format!(
                "station: {} | frames in {} | input peak {:.1} dBFS | input {:.1} LUFS | FM out {:.1} LUFS | silent {}",
                r.desc,
                shared.input_frames.load(std::sync::atomic::Ordering::Relaxed),
                20.0 * meters::take(&m.in_l).max(1e-9).log10(),
                meters::get(&m.in_lufs_m),
                meters::get(&m.fm.lufs_m),
                shared.input_silent.load(std::sync::atomic::Ordering::Relaxed)
            ));
        }
        Err(e) => say(format!("station failed: {e}")),
    }
    if let Some(p) = out_path {
        let _ = std::fs::write(p, report);
    }
}

/// Draw the app icon (three rising blue bars on a dark rounded square), 1024 px square.
fn icon() -> image::RgbaImage {
    let n = 1024u32;
    let mut img = image::RgbaImage::new(n, n);
    let (m, r) = (100.0f32, 185.0f32); // margin and corner radius, as macOS icons use
    let inside_rounded = |x: f32, y: f32| {
        let (lo, hi) = (m, n as f32 - m);
        if x < lo || x > hi || y < lo || y > hi {
            return false;
        }
        let cx = x.clamp(lo + r, hi - r);
        let cy = y.clamp(lo + r, hi - r);
        (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    };
    let bars = [(330.0f32, 610.0f32), (465.0, 470.0), (600.0, 330.0)]; // (left, top)
    let (bar_w, bottom) = (105.0f32, 715.0f32);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // 4x4 supersampling for smooth edges
            let mut cover = 0.0;
            for sy in 0..4 {
                for sx in 0..4 {
                    if inside_rounded(x as f32 + (sx as f32 + 0.5) / 4.0, y as f32 + (sy as f32 + 0.5) / 4.0) {
                        cover += 1.0 / 16.0;
                    }
                }
            }
            if cover == 0.0 {
                continue;
            }
            let t = (fy - m) / (n as f32 - 2.0 * m);
            let mut c = [44.0 - 22.0 * t, 54.0 - 26.0 * t, 74.0 - 34.0 * t];
            for (bx, top) in bars {
                if fx >= bx && fx <= bx + bar_w && fy >= top && fy <= bottom {
                    let k = (fy - top) / (bottom - top);
                    c = [40.0 + 30.0 * (1.0 - k), 120.0 + 60.0 * (1.0 - k), 230.0 - 10.0 * k];
                }
            }
            img.put_pixel(x, y, image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, (cover * 255.0) as u8]));
        }
    }
    img
}
