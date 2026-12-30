//! The screen. Layout follows the original: top bar (station, host, CPU load, menu, station
//! numbers), processing and loudness meters, loudness graphs, then the menu area exactly as the
//! original lays it out: a row of station / Common / Client Audio buttons and Overview, Undo,
//! FM, MPX, A, B, Streaming tabs, two rows of menu buttons, an info bar (Author, Adjustment
//! Level) and the selected menu's pages.

use crate::audio::{self, DeviceList, Running, Source, StationShared, NO_DEVICE};
use crate::dsp::Biquad;
use crate::meters::{MeterView, PathView};
use crate::mic::{self, MicStatus};
use crate::params::{
    self, AgcParams, AppSettings, BandParams, BassSlope, EqType, FmOutputMode, Level, Patch, PreEmphasis, ProcParams, StationConfig, UndoParams, Wb2Mode, MAX_BANDS, UNDO_BANDS,
};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const BG: Color32 = Color32::from_rgb(20, 25, 34);
const FRAME: Color32 = Color32::from_rgb(44, 52, 66);
const METER_BG: Color32 = Color32::from_rgb(9, 12, 24);
const EDGE: Color32 = Color32::from_rgb(8, 10, 14);
const TEXT_DIM: Color32 = Color32::from_rgb(170, 180, 196);
const BTN_TOP: Color32 = Color32::from_rgb(78, 90, 110);
const BTN_BOT: Color32 = Color32::from_rgb(44, 52, 66);
const SEL_TOP: Color32 = Color32::from_rgb(98, 128, 176);
const SEL_BOT: Color32 = Color32::from_rgb(58, 84, 128);
const YELLOW: Color32 = Color32::from_rgb(236, 190, 40);
const ORANGE: Color32 = Color32::from_rgb(214, 110, 30);
const GREEN: Color32 = Color32::from_rgb(110, 210, 60);
const AMBER: Color32 = Color32::from_rgb(240, 176, 60);
const RED: Color32 = Color32::from_rgb(220, 40, 40);
const DARK_RED: Color32 = Color32::from_rgb(130, 20, 20);
const MODIFIED: Color32 = Color32::from_rgb(255, 214, 64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Overview,
    Undo,
    Fm,
    Mpx,
    A,
    B,
    Streaming,
}

const TABS: [Tab; 7] = [Tab::Overview, Tab::Undo, Tab::Fm, Tab::Mpx, Tab::A, Tab::B, Tab::Streaming];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Undo => "Undo",
            Tab::Fm => "FM",
            Tab::Mpx => "MPX",
            Tab::A => "A",
            Tab::B => "B",
            Tab::Streaming => "Streaming",
        }
    }
    fn path(self) -> Option<PathSel> {
        match self {
            Tab::Fm => Some(PathSel::Fm),
            Tab::A => Some(PathSel::A),
            Tab::B => Some(PathSel::B),
            Tab::Streaming => Some(PathSel::St),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Area {
    Common,
    Client,
    Tab(Tab),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PathSel {
    Fm,
    A,
    B,
    St,
}

impl PathSel {
    fn short(self) -> &'static str {
        match self {
            PathSel::Fm => "FM",
            PathSel::A => "HD A",
            PathSel::B => "HD B",
            PathSel::St => "Stream",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    Status,
    Chain,
    AudioIo,
    AutoBalance,
    StationSettings,
    Display,
    LinkStatus,
    UndoMain,
    Declipper,
    Weighting,
    DetectorRatio,
    PeakDetector,
    ExpLevels,
    ExpRates,
    ExpRatios,
    UndoPresets,
    LoadPreset,
    SavePreset,
    Protection,
    AboutPreset,
    BInput,
    BEnhance,
    BGainRiding,
    BMultiband,
    BFinal,
    Phase,
    Expanders,
    InputAgc,
    Wb1,
    SolarPlexus,
    Peq,
    StereoEnh,
    MbSetup,
    MbAgc,
    MbComp,
    MbThresholds,
    DryVoice,
    Wb2,
    Wb3,
    BandMix,
    Final,
    MpxClipper,
    Bypass,
    StereoGen,
    AutoPilot,
    PowerLimit,
    Rds,
    MpxMeter,
    Common,
    Client,
}

impl Menu {
    fn label(self) -> &'static str {
        use Menu::*;
        match self {
            Status => "Status",
            Chain => "Signal Chain",
            AudioIo => "Audio I/O",
            AutoBalance => "Auto Balance",
            StationSettings => "Station Settings",
            Display => "Display Settings",
            LinkStatus => "Link Status",
            UndoMain => "Undo Main",
            Declipper => "Declipper",
            Weighting => "Band Weighting",
            DetectorRatio => "Detector to Ratio",
            PeakDetector => "Peak Detector",
            ExpLevels => "Expander Levels",
            ExpRates => "Expander Rates",
            ExpRatios => "Expander Ratios",
            UndoPresets => "Undo Presets",
            LoadPreset => "Load Preset",
            SavePreset => "Save Preset",
            Protection => "Preset Protection",
            AboutPreset => "About Preset",
            BInput => "Input Conditioning",
            BEnhance => "Enhance",
            BGainRiding => "Gain Riding",
            BMultiband => "Multiband",
            BFinal => "Final",
            Phase => "Phase Processing",
            Expanders => "Downward Expanders",
            InputAgc => "Input AGC",
            Wb1 => "Wideband AGC 1",
            SolarPlexus => "Solar Plexus",
            Peq => "Parametric Equalizer",
            StereoEnh => "Stereo Enhancer",
            MbSetup => "Multiband Setup",
            MbAgc => "Multiband AGC",
            MbComp => "MB Compr",
            MbThresholds => "MB Thresh",
            DryVoice => "Dry Voice Detection",
            Wb2 => "Wideband AGC 2",
            Wb3 => "Wideband AGC 3",
            BandMix => "Band Mix",
            Final => "Final",
            MpxClipper => "MPX Clipper",
            Bypass => "Bypass",
            StereoGen => "Stereo Generator",
            AutoPilot => "Auto Pilot",
            PowerLimit => "Power Limit",
            Rds => "RDS",
            MpxMeter => "MPX Meter",
            Common => "Common",
            Client => "Client Audio",
        }
    }
    /// The menu's pages (left-hand buttons); Expert adds the deeper ones.
    fn pages(self, level: Level) -> Vec<&'static str> {
        use Menu::*;
        let expert = level == Level::Expert;
        let mut v: Vec<&'static str> = match self {
            AudioIo => vec!["Status", "Input", "FM Output", "HD Outputs"],
            Peq => vec!["Bands", "Curve"],
            InputAgc | Wb1 | Wb2 | Wb3 => vec!["Main"],
            MbAgc => vec!["Main", "Levels", "Speed"],
            MbComp => vec!["Main", "Speed"],
            Expanders => vec!["Levels", "Speed"],
            DryVoice => vec!["Main", "AGC Speed", "AGC Target"],
            StereoEnh => vec!["Main", "Bands"],
            Final => vec!["Bass Clipper", "Clip & Limit", "Loudness Limiter"],
            Rds => vec!["Main", "Text"],
            _ => vec![],
        };
        if expert {
            match self {
                InputAgc | Wb1 | Wb2 | Wb3 => v.push("Sidechain PEQ"),
                MbAgc => v.push("Ratio Override"),
                MbComp => v.push("Delay"),
                DryVoice => v.push("Lim Target"),
                _ => {}
            }
        }
        v
    }
    /// Menus whose pages edit the preset (and so obey Preset Protection).
    fn edits_preset(self) -> bool {
        use Menu::*;
        matches!(
            self,
            BInput | BEnhance | BGainRiding | BMultiband | BFinal | Phase | Expanders | InputAgc | Wb1 | SolarPlexus | Peq | StereoEnh | MbSetup | MbAgc | MbComp | MbThresholds | DryVoice | Wb2 | Wb3 | BandMix | Final | Bypass
        )
    }
}

const OVERVIEW_MENUS: [Menu; 7] = [Menu::Status, Menu::Chain, Menu::AudioIo, Menu::AutoBalance, Menu::StationSettings, Menu::LinkStatus, Menu::Display];
const UNDO_MENUS: [Menu; 9] =
    [Menu::UndoMain, Menu::Declipper, Menu::Weighting, Menu::DetectorRatio, Menu::PeakDetector, Menu::ExpLevels, Menu::ExpRates, Menu::ExpRatios, Menu::UndoPresets];
const MPX_MENUS: [Menu; 6] = [Menu::StereoGen, Menu::AutoPilot, Menu::MpxClipper, Menu::PowerLimit, Menu::Rds, Menu::MpxMeter];

fn processing_menus(level: Level, path: PathSel) -> Vec<Menu> {
    use Menu::*;
    let mut v = vec![LoadPreset, SavePreset, Protection, AboutPreset];
    match level {
        Level::Basic => v.extend([BInput, BEnhance, BGainRiding, BMultiband, BFinal, Bypass]),
        _ => {
            v.extend([Phase, Expanders, InputAgc, Wb1, SolarPlexus, Peq, StereoEnh, MbSetup, MbAgc, MbComp, MbThresholds, DryVoice, Wb2, Wb3, BandMix, Final]);
            if path == PathSel::Fm {
                v.push(MpxClipper);
            }
            v.push(Bypass);
        }
    }
    v.extend([LinkStatus, Display]);
    v
}

type Getter = fn(&mut BandParams) -> &mut f32;
type BandRow = (&'static str, Getter, std::ops::RangeInclusive<f32>, usize);

fn slot(c: &StationConfig, p: PathSel) -> (&ProcParams, &ProcParams, &Option<ProcParams>) {
    match p {
        PathSel::Fm => (&c.fm, &c.fm_loaded, &c.fm_backup),
        PathSel::A => (&c.hd, &c.hd_loaded, &c.hd_backup),
        PathSel::B => (&c.extra[0].params, &c.extra[0].loaded, &c.extra[0].backup),
        PathSel::St => (&c.extra[1].params, &c.extra[1].loaded, &c.extra[1].backup),
    }
}

fn slot_mut(c: &mut StationConfig, p: PathSel) -> (&mut ProcParams, &mut ProcParams, &mut Option<ProcParams>) {
    match p {
        PathSel::Fm => (&mut c.fm, &mut c.fm_loaded, &mut c.fm_backup),
        PathSel::A => (&mut c.hd, &mut c.hd_loaded, &mut c.hd_backup),
        PathSel::B => {
            let e = &mut c.extra[0];
            (&mut e.params, &mut e.loaded, &mut e.backup)
        }
        PathSel::St => {
            let e = &mut c.extra[1];
            (&mut e.params, &mut e.loaded, &mut e.backup)
        }
    }
}

fn path_enabled(c: &StationConfig, p: PathSel) -> bool {
    match p {
        PathSel::Fm => c.fm_core,
        PathSel::A => c.hd_core,
        PathSel::B => c.extra[0].enabled,
        PathSel::St => c.extra[1].enabled,
    }
}

fn set_path_enabled(c: &mut StationConfig, p: PathSel, on: bool) {
    match p {
        PathSel::Fm => c.fm_core = on,
        PathSel::A => c.hd_core = on,
        PathSel::B => c.extra[0].enabled = on,
        PathSel::St => c.extra[1].enabled = on,
    }
}

fn path_view(v: &MeterView, p: PathSel) -> &PathView {
    match p {
        PathSel::Fm => &v.fm,
        PathSel::A => &v.hd,
        PathSel::B => &v.extra[0],
        PathSel::St => &v.extra[1],
    }
}

struct StationRt {
    shared: Arc<StationShared>,
    running: Option<Running>,
    view: MeterView,
    history: VecDeque<(f32, f32, f32)>,
    in_hold: f32,
    out_hold: f32,
    error: Option<String>,
    pushed: StationConfig,
    /// The network addresses the running audio was started with.
    net_addrs_running: String,
}

fn net_addrs(c: &StationConfig) -> String {
    format!("{}|{}|{}|{}", c.mpx_net_addr, c.aes67_in_addr, c.aes67_fm_addr, c.aes67_hd_addr)
}

/// The SDP of a running network output, to copy or save for the receiving equipment.
/// Returns an error message when saving failed.
fn sdp_export(ui: &mut egui::Ui, shared: &StationShared, label: &str) -> Option<String> {
    let sdp = shared.aes67_sdp.lock().ok().and_then(|l| l.iter().find(|(n, _)| n == label).map(|(_, s)| s.clone()))?;
    let mut error = None;
    ui.horizontal(|ui| {
        field_label(ui, "Stream Description (SDP)", false);
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(sdp.clone());
        }
        if ui.button("Save…").clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter("SDP", &["sdp"]).set_file_name(format!("{label}.sdp")).save_file() {
                error = std::fs::write(&f, &sdp).err().map(|e| format!("Could not save {}: {e}", f.display()));
            }
        }
    });
    ui.label(RichText::new(sdp.trim_end()).monospace().size(10.5).color(TEXT_DIM));
    error
}

/// A line under a stream address field: what the address means, or what's wrong with it.
fn stream_line(ui: &mut egui::Ui, addr: &str, detail: impl Fn(&audio::StreamAddr) -> String) {
    match audio::stream_addr(addr) {
        Ok(a) => note(ui, &format!("{}{}", a.label(), detail(&a))),
        Err(e) => {
            ui.label(RichText::new(e).size(12.0).color(AMBER));
        }
    }
}

/// An address:port field; true when the person has finished editing it.
fn addr_field(ui: &mut egui::Ui, label: &str, addr: &mut String) -> bool {
    ui.horizontal(|ui| {
        field_label(ui, label, false);
        ui.add(egui::TextEdit::singleline(addr).desired_width(220.0)).lost_focus()
    })
    .inner
}

pub struct ProcessorApp {
    settings: AppSettings,
    st: Vec<StationRt>,
    sel: usize,
    area: Area,
    menu: Menu,
    page: usize,
    path: PathSel,
    devices: DeviceList,
    host: String,
    mic: MicStatus,
    mic_timer: f32,
    factory: Vec<ProcParams>,
    user_presets: Vec<ProcParams>,
    factory_undo: Vec<UndoParams>,
    user_undo: Vec<UndoParams>,
    highlighted: Option<String>,
    diff: bool,
    show_description: bool,
    save_name: String,
    confirm_overwrite: bool,
    message: Option<(String, bool)>,
    /// Network interfaces to choose from: (name, address).
    interfaces: Vec<(String, std::net::Ipv4Addr)>,
    /// The SDP text being pasted for a network input, and what came of using it.
    sdp_text: String,
    sdp_msg: Option<(String, bool)>,
    shot: Option<ShotState>,
}

struct ShotState {
    path: std::path::PathBuf,
    frames: u32,
    requested: bool,
    done: Arc<std::sync::atomic::AtomicBool>,
}

pub fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = FRAME;
    v.extreme_bg_color = METER_BG;
    v.faint_bg_color = FRAME;
    v.selection.bg_fill = SEL_BOT;
    v.widgets.inactive.bg_fill = Color32::from_rgb(58, 68, 86);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(58, 68, 86);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(72, 86, 108);
    v.widgets.active.weak_bg_fill = SEL_BOT;
    v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(225, 230, 238);
    v.widgets.inactive.fg_stroke.color = Color32::WHITE;
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 5.0);
        s.spacing.slider_width = 190.0;
    });
}

fn agc_ctls(ui: &mut egui::Ui, a: &mut AgcParams, b: &AgcParams, leveler: bool) {
    tog(ui, "Enable", &mut a.enable, b.enable);
    tog(ui, "Bypass", &mut a.bypass, b.bypass);
    ctl(ui, if leveler { "Target" } else { "Threshold" }, &mut a.target_db, b.target_db, -36.0..=-4.0, " dBFS", 1, false);
    ctl(ui, "Max Gain", &mut a.range_db, b.range_db, 0.0..=24.0, " dB", 1, false);
    ctl(ui, "Max G/R", &mut a.max_gr_db, b.max_gr_db, 0.0..=30.0, " dB", 1, false);
    ctl(ui, "Ratio", &mut a.ratio, b.ratio, 1.0..=20.0, ":1", 1, true);
    ctl(ui, "Attack", &mut a.attack_ms, b.attack_ms, 1.0..=20000.0, " ms", 0, true);
    ctl(ui, "Release", &mut a.release_ms, b.release_ms, 10.0..=30000.0, " ms", 0, true);
    ctl(ui, "Progressive Release", &mut a.progressive, b.progressive, 0.0..=10.0, "", 1, false);
    ctl(ui, "Gating Threshold", &mut a.gate_db, b.gate_db, GATE_MIN_DBFS..=-20.0, " dBFS", 1, false);
    ctl(ui, "Freeze Threshold", &mut a.freeze_db, b.freeze_db, GATE_MIN_DBFS..=-30.0, " dBFS", 1, false);
    ctl(ui, "Sidechain Delay", &mut a.sc_delay_ms, b.sc_delay_ms, 0.0..=50.0, " ms", 1, false);
}

fn sc_peq_ctls(ui: &mut egui::Ui, id: &str, a: &mut AgcParams, b: &AgcParams) {
    for (i, e) in a.sc_peq.iter_mut().enumerate() {
        let be = b.sc_peq[i];
        group(ui, &format!("Sidechain PEQ {}", i + 1));
        let items = EqType::ALL.map(|k| (k, k.label()));
        combo(ui, &format!("{id}_scm{i}"), "Mode", &mut e.kind, be.kind, &items);
        ctl(ui, "Frequency", &mut e.freq, be.freq, 20.0..=16000.0, " Hz", 0, true);
        oct_ctl(ui, &mut e.q, be.q);
        ctl(ui, "Level", &mut e.level_db, be.level_db, -15.0..=15.0, " dB", 1, false);
    }
    note(ui, "The sidechain EQ shapes only what the detector hears, making the stage more or less sensitive to some frequencies.");
}

fn hostname() -> String {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().split('.').next().unwrap_or("").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".into())
}

// ---------- drawing helpers ----------

fn vgrad(p: &egui::Painter, r: Rect, top: Color32, bot: Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(r.left_top(), top);
    m.colored_vertex(r.right_top(), top);
    m.colored_vertex(r.right_bottom(), bot);
    m.colored_vertex(r.left_bottom(), bot);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(m));
}

fn ramp(t: f32) -> Color32 {
    let stops = [(0.0, [30, 40, 200]), (0.3, [20, 150, 220]), (0.55, [40, 200, 70]), (0.8, [230, 220, 30]), (1.0, [230, 40, 30])];
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if t <= b {
            let k = (t - a) / (b - a);
            let mix = |i: usize| (ca[i] as f32 + (cb[i] as f32 - ca[i] as f32) * k) as u8;
            return Color32::from_rgb(mix(0), mix(1), mix(2));
        }
    }
    Color32::from_rgb(230, 40, 30)
}

fn hramp(p: &egui::Painter, r: Rect, frac: f32) {
    let frac = frac.clamp(0.0, 1.0);
    let steps = 40;
    let mut m = egui::Mesh::default();
    let fill_w = r.width() * frac;
    for i in 0..=steps {
        let x = r.min.x + fill_w * i as f32 / steps as f32;
        let c = ramp((x - r.min.x) / r.width());
        m.colored_vertex(Pos2::new(x, r.min.y), c);
        m.colored_vertex(Pos2::new(x, r.max.y), c);
        if i > 0 {
            let k = (i * 2) as u32;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(m));
}

/// LED-style segments between two fractions of a vertical meter (0 = bottom, 1 = top).
fn vseg_range(p: &egui::Painter, r: Rect, from: f32, to: f32, color: Color32) {
    let n = 24;
    let seg_h = r.height() / n as f32;
    let (a, b) = if from < to { (from, to) } else { (to, from) };
    let i0 = (a.clamp(0.0, 1.0) * n as f32).round() as usize;
    let i1 = (b.clamp(0.0, 1.0) * n as f32).round() as usize;
    for i in i0..i1 {
        let y = r.max.y - (i + 1) as f32 * seg_h;
        p.rect_filled(Rect::from_min_size(Pos2::new(r.min.x + 1.0, y + 1.0), Vec2::new(r.width() - 2.0, seg_h - 2.0)), 0, color);
    }
}

fn panel_box(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, 2, FRAME);
    p.rect_stroke(r, 2, Stroke::new(1.0, EDGE), StrokeKind::Inside);
}

fn button_face(p: &egui::Painter, r: Rect, selected: bool, hovered: bool) {
    let (t, b) = if selected { (SEL_TOP, SEL_BOT) } else { (BTN_TOP, BTN_BOT) };
    let (t, b) = if hovered && !selected { (t.gamma_multiply(1.15), b.gamma_multiply(1.15)) } else { (t, b) };
    vgrad(p, r, t, b);
    p.rect_stroke(r, 0, Stroke::new(1.0, EDGE), StrokeKind::Inside);
    p.line_segment([r.left_top() + Vec2::new(1.0, 1.0), r.right_top() + Vec2::new(-1.0, 1.0)], Stroke::new(1.0, Color32::from_white_alpha(40)));
}

fn big_button(ui: &mut egui::Ui, r: Rect, id: &str, text: &str, selected: bool, size: f32, enabled: bool) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    button_face(p, r, selected, resp.hovered() && enabled);
    let color = if enabled { Color32::WHITE } else { Color32::from_rgb(120, 128, 140) };
    let galley = p.layout(text.to_string(), FontId::proportional(size), color, r.width() - 8.0);
    let pos = r.center() - galley.size() / 2.0;
    p.galley(pos, galley, color);
    resp
}

// ---------- controls, drawn like the original: wide value bars and on/off buttons ----------

thread_local! {
    /// Width of one control in the current page (set by the lower area before drawing it).
    static TILE_W: std::cell::Cell<f32> = const { std::cell::Cell::new(320.0) };
}
const TILE_H: f32 = 34.0;
// Control ranges read from the program's control registrations (fn 0x1416d9000..0x1416e0000):
// ng_threshold / gating_threshold / freeze_threshold go down to -90 dBFS, mb_gating_threshold
// -90..0 dBFS; stereo_enhancer_max_gain / max_attenuation 0..18 dB; mbcomp_range up to 25 dB;
// mbcomp_sidechain_delay up to 40 ms; PEQ width is a bandwidth in octaves (peq_q, 0.1 steps).
const GATE_MIN_DBFS: f32 = -90.0;
const ST_MAX_GAIN_DB: f32 = 18.0;
const MB_COMP_RANGE_MAX_DB: f32 = 25.0;
const MB_COMP_SC_DELAY_MAX_MS: f32 = 40.0;

/// An EQ width shown as the program shows it, a bandwidth in octaves, kept as Q underneath:
/// Q = sqrt(2^N) / (2^N - 1).
fn oct_ctl(ui: &mut egui::Ui, q: &mut f32, base_q: f32) {
    let to_oct = |q: f32| {
        let q = q.max(0.05);
        // invert Q(N): 2^N = 1 + 1/(2Q^2) + sqrt((1 + 1/(2Q^2))^2 - 1)
        let a = 1.0 + 1.0 / (2.0 * q * q);
        (a + (a * a - 1.0).sqrt()).log2()
    };
    let to_q = |n: f32| {
        let p = 2f32.powf(n.max(0.01));
        p.sqrt() / (p - 1.0)
    };
    let mut n = to_oct(*q);
    let base_n = to_oct(base_q);
    let before = n;
    ctl(ui, "Bandwidth", &mut n, base_n, 0.1..=4.0, " oct", 2, false);
    if (n - before).abs() > 1e-5 {
        *q = to_q(n);
    }
}
/// MPX power limit range: -30..90 tenths of a dB (sub_141364480).
const MPX_POWER_LIMIT_MIN_DBR: f32 = -3.0;
const MPX_POWER_LIMIT_MAX_DBR: f32 = 9.0;
const FILL_TOP: Color32 = Color32::from_rgb(132, 148, 174);
const FILL_BOT: Color32 = Color32::from_rgb(76, 88, 110);

fn tile_w() -> f32 {
    TILE_W.with(|w| w.get())
}

/// Reserve one control-sized rectangle in the page.
fn tile(ui: &mut egui::Ui, id: egui::Id, sense: Sense) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(tile_w(), TILE_H), Sense::hover());
    let sense = if ui.is_enabled() { sense } else { Sense::hover() };
    ui.interact(rect, id, sense)
}

/// A plain label in front of the device pickers and other non-preset fields.
fn field_label(ui: &mut egui::Ui, text: &str, changed: bool) {
    let c = if changed { MODIFIED } else { TEXT_DIM };
    ui.add_sized([170.0, 20.0], egui::Label::new(RichText::new(text).color(c)));
}

/// The bar button face: dark gradient, rounded, a light top edge.
fn tile_face(p: &egui::Painter, r: Rect, hovered: bool) {
    let (t, b) = if hovered { (BTN_TOP.gamma_multiply(1.12), BTN_BOT.gamma_multiply(1.12)) } else { (BTN_TOP, BTN_BOT) };
    vgrad(p, r, t, b);
    p.line_segment([r.left_top() + Vec2::new(2.0, 1.0), r.right_top() + Vec2::new(-2.0, 1.0)], Stroke::new(1.0, Color32::from_white_alpha(55)));
}

fn tile_text(ui: &egui::Ui, r: Rect, text: &str, color: Color32) {
    let color = if ui.is_enabled() { color } else { color.gamma_multiply(0.55) };
    let p = ui.painter();
    let galley = p.layout(text.to_string(), FontId::proportional(13.5), color, r.width() - 12.0);
    p.galley(r.center() - galley.size() / 2.0, galley, color);
}

fn tile_border(ui: &egui::Ui, r: Rect, focus: bool) {
    let c = if focus { Color32::from_rgb(150, 170, 205) } else { EDGE };
    ui.painter().rect_stroke(r, 3, Stroke::new(1.0, c), StrokeKind::Inside);
}

fn frac_of(v: f32, lo: f32, hi: f32, log: bool) -> f32 {
    if log {
        ((v.max(1e-6) / lo.max(1e-6)).ln() / (hi.max(1e-6) / lo.max(1e-6)).ln()).clamp(0.0, 1.0)
    } else {
        ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
    }
}

fn value_of(t: f32, lo: f32, hi: f32, log: bool) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if log { lo.max(1e-6) * (hi.max(1e-6) / lo.max(1e-6)).powf(t) } else { lo + (hi - lo) * t }
}

/// A value control like the original's: a wide bar reading "Name: value", lit up to the value.
/// Drag sideways or scroll to change it, double-click to type a number, right-click to put
/// back the preset's value. Changed values read in yellow, with a mark where the preset had it.
#[allow(clippy::too_many_arguments)]
fn ctl(ui: &mut egui::Ui, label: &str, v: &mut f32, base: f32, range: std::ops::RangeInclusive<f32>, suffix: &str, dec: usize, log: bool) {
    let (lo, hi) = (*range.start(), *range.end());
    let id = ui.scope_id().with(("ctl", label, ui.next_auto_id()));
    let resp = tile(ui, id, Sense::click_and_drag());
    let r = resp.rect;
    let edit_id = id.with("edit");
    let editing = ui.data(|d| d.get_temp::<String>(edit_id));
    if let Some(mut text) = editing {
        let te = ui.put(r.shrink(3.0), egui::TextEdit::singleline(&mut text).align(egui::Align2::CENTER_CENTER).font(FontId::proportional(14.0)));
        te.request_focus();
        let done = te.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter));
        if done {
            let num: String = text.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')).collect();
            if let Ok(x) = num.parse::<f32>() {
                *v = x.clamp(lo, hi);
            }
            ui.data_mut(|d| d.remove::<String>(edit_id));
        } else {
            ui.data_mut(|d| d.insert_temp(edit_id, text));
        }
        return;
    }
    let mut t = frac_of(*v, lo, hi, log);
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        let fine = if ui.input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
        t += dx / r.width() * fine;
        *v = value_of(t, lo, hi, log);
    }
    if resp.hovered() && ui.is_enabled() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            t += scroll / 2000.0;
            *v = value_of(t, lo, hi, log);
        }
    }
    if resp.double_clicked() {
        ui.data_mut(|d| d.insert_temp(edit_id, format!("{:.*}", dec, *v)));
    }
    if resp.secondary_clicked() {
        *v = base;
    }
    let p = ui.painter();
    tile_face(p, r, resp.hovered());
    let t = frac_of(*v, lo, hi, log);
    if t > 0.0 {
        let fr = Rect::from_min_max(r.min, Pos2::new(r.min.x + r.width() * t, r.max.y));
        vgrad(p, fr, FILL_TOP, FILL_BOT);
        p.line_segment([fr.left_top() + Vec2::new(2.0, 1.0), fr.right_top() + Vec2::new(-1.0, 1.0)], Stroke::new(1.0, Color32::from_white_alpha(70)));
    }
    let changed = (*v - base).abs() > 1e-4;
    if changed {
        let x = r.min.x + r.width() * frac_of(base, lo, hi, log);
        let y = r.max.y;
        p.add(egui::Shape::convex_polygon(vec![Pos2::new(x, y - 6.0), Pos2::new(x - 5.0, y), Pos2::new(x + 5.0, y)], MODIFIED, Stroke::NONE));
    }
    tile_border(ui, r, resp.dragged() || resp.has_focus());
    tile_text(ui, r, &format!("{label}: {:.*}{suffix}", dec, *v), if changed { MODIFIED } else { Color32::WHITE });
    resp.on_hover_text("Drag sideways or scroll to change (Shift for fine steps). Double-click to type a value, right-click to put back the preset's value.");
}

/// An on/off button like the original's: the name, and a square on the right that lights
/// yellow when it's on. The name reads in yellow when it differs from the preset.
fn tog(ui: &mut egui::Ui, label: &str, v: &mut bool, base: bool) {
    let id = ui.scope_id().with(("tog", label, ui.next_auto_id()));
    let resp = tile(ui, id, Sense::click());
    if resp.clicked() {
        *v = !*v;
    }
    let r = resp.rect;
    let p = ui.painter();
    tile_face(p, r, resp.hovered());
    let sq = r.height() - 10.0;
    let well = Rect::from_min_max(Pos2::new(r.max.x - sq - 14.0, r.min.y), r.max);
    p.line_segment([well.left_top() + Vec2::new(0.0, 3.0), well.left_bottom() - Vec2::new(0.0, 3.0)], Stroke::new(1.0, EDGE));
    let box_r = Rect::from_center_size(well.center(), Vec2::splat(sq));
    if *v {
        vgrad(p, box_r, Color32::from_rgb(255, 240, 90), Color32::from_rgb(214, 170, 0));
    } else {
        vgrad(p, box_r, Color32::from_rgb(40, 46, 58), Color32::from_rgb(24, 28, 38));
    }
    p.rect_stroke(box_r, 1, Stroke::new(1.0, EDGE), StrokeKind::Outside);
    tile_border(ui, r, false);
    let text_r = Rect::from_min_max(r.min, Pos2::new(well.min.x, r.max.y));
    tile_text(ui, text_r, label, if *v != base { MODIFIED } else { Color32::WHITE });
}

/// A choice button: "Name: choice"; click for the list.
fn combo<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, label: &str, v: &mut T, base: T, items: &[(T, &str)]) {
    let rid = ui.scope_id().with(("combo", id));
    let resp = tile(ui, rid, Sense::click());
    let r = resp.rect;
    let cur = items.iter().find(|(x, _)| x == v).map(|(_, s)| *s).unwrap_or("");
    let p = ui.painter();
    tile_face(p, r, resp.hovered());
    p.text(Pos2::new(r.max.x - 14.0, r.center().y), Align2::CENTER_CENTER, "▾", FontId::proportional(13.0), TEXT_DIM);
    tile_border(ui, r, false);
    tile_text(ui, r, &format!("{label}: {cur}"), if *v != base { MODIFIED } else { Color32::WHITE });
    egui::Popup::menu(&resp).width(r.width()).show(|ui| {
        for (x, s) in items {
            ui.selectable_value(v, *x, *s);
        }
    });
}

/// Start a new column of controls with a small title above it (in column pages).
fn group(ui: &mut egui::Ui, title: &str) {
    let top = ui.max_rect().min.y;
    let at_top = ui.cursor().min.y.is_nan() || ui.cursor().min.y <= top + 1.0;
    if !at_top && ui.layout().main_wrap() {
        let h = ui.available_rect_before_wrap().height();
        if h > 0.0 {
            ui.allocate_exact_size(Vec2::new(tile_w(), h), Sense::hover());
        }
    }
    let (r, _) = ui.allocate_exact_size(Vec2::new(tile_w(), 18.0), Sense::hover());
    ui.painter().text(r.left_bottom() + Vec2::new(2.0, -2.0), Align2::LEFT_BOTTOM, title, FontId::proportional(12.0), TEXT_DIM);
}

fn info_row(ui: &mut egui::Ui, k: &str, v: String) {
    ui.label(RichText::new(k).color(TEXT_DIM));
    ui.label(RichText::new(v).color(Color32::WHITE));
    ui.end_row();
}

fn note(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(12.0).color(TEXT_DIM));
}

/// Per-band values in a grid (one column per active band), with live gain read-outs.
fn band_grid(ui: &mut egui::Ui, id: &str, p: &mut ProcParams, b: &ProcParams, pv: &PathView, rows: &[BandRow]) {
    let _ = id;
    let nb = p.mb_bands.clamp(2, MAX_BANDS);
    if rows.is_empty() {
        group(ui, "Gain now, by band (AGC / Comp / Lim)");
        for k in 0..nb {
            ui.label(RichText::new(format!("Band {}:  {:+.1}  /  {:.1}  /  {:.1} dB", k + 1, pv.band_agc_db[k], pv.band_comp_db[k], pv.band_lim_db[k])).color(TEXT_DIM));
        }
        return;
    }
    for k in 0..nb {
        group(ui, &format!("Band {}  ·  AGC {:+.1}  Comp {:.1}  Lim {:.1}", k + 1, pv.band_agc_db[k], pv.band_comp_db[k], pv.band_lim_db[k]));
        for (name, get, range, dec) in rows {
            let mut bb = b.bands[k];
            let base_v = *get(&mut bb);
            let label = name.split(" (").next().unwrap_or(name);
            let unit = name.split_once('(').map(|(_, u)| format!(" {}", u.trim_end_matches(')'))).unwrap_or_default();
            ctl(ui, label, get(&mut p.bands[k]), base_v, range.clone(), &unit, *dec, false);
        }
    }
}

fn eq_curve(ui: &mut egui::Ui, p: &ProcParams) {
    let fs = 48_000.0;
    let w = 3.0 * tile_w();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 220.0), Sense::hover());
    let pt = ui.painter();
    pt.rect_filled(rect, 0, METER_BG);
    let fx = |f: f32| rect.min.x + ((f / 20.0).log10() / (1000.0f32).log10()) * rect.width();
    let gy = |g: f32| rect.center().y - g / 15.0 * rect.height() * 0.5;
    for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        pt.line_segment([Pos2::new(fx(f), rect.min.y), Pos2::new(fx(f), rect.max.y)], Stroke::new(1.0, Color32::from_rgb(34, 42, 62)));
        let lbl = if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") };
        pt.text(Pos2::new(fx(f), rect.max.y - 4.0), Align2::CENTER_BOTTOM, lbl, FontId::proportional(9.5), TEXT_DIM);
    }
    pt.line_segment([Pos2::new(rect.min.x, gy(0.0)), Pos2::new(rect.max.x, gy(0.0))], Stroke::new(1.0, Color32::from_rgb(70, 80, 100)));
    let mut filters: Vec<Biquad> = p
        .eq
        .iter()
        .filter(|e| e.enabled && p.eq_enable)
        .map(|e| {
            let mut b = Biquad::default();
            b.eq(fs, e.kind, e.freq, e.gain_db, e.q);
            b
        })
        .collect();
    let mut m = [Biquad::default(); 4];
    m[0].low_shelf(fs, 60.0, p.deep_bass, 0.707);
    m[1].peaking(fs, 250.0, p.warmth, 0.8);
    m[2].peaking(fs, 3500.0, p.presence, 0.9);
    m[3].high_shelf(fs, 9000.0, p.brilliance, 0.707);
    filters.extend(m);
    let pts: Vec<Pos2> = (0..200)
        .map(|i| {
            let f = 20.0 * 1000f32.powf(i as f32 / 199.0);
            let g: f32 = filters.iter().map(|b| b.response_db(fs, f)).sum();
            Pos2::new(fx(f), gy(g.clamp(-15.0, 15.0)))
        })
        .collect();
    pt.add(egui::Shape::line(pts, Stroke::new(2.0, YELLOW)));
    pt.text(rect.min + Vec2::new(6.0, 6.0), Align2::LEFT_TOP, "EQ + spectral balance (+15 / -15 dB)", FontId::proportional(10.5), TEXT_DIM);
}

fn loudness_graph(ui: &mut egui::Ui, r: Rect, data: &[f32], secs: f32, title: &str, color: Color32) {
    let p = ui.painter();
    panel_box(p, r);
    let g = r.shrink2(Vec2::new(6.0, 4.0));
    p.rect_filled(g, 0, METER_BG);
    let plot = Rect::from_min_max(Pos2::new(g.min.x + 56.0, g.min.y + 18.0), Pos2::new(g.max.x - 4.0, g.max.y - 6.0));
    let grid = Color32::from_rgb(40, 48, 70);
    for k in 0..=10 {
        let x = plot.min.x + plot.width() * k as f32 / 10.0;
        p.line_segment([Pos2::new(x, plot.min.y), Pos2::new(x, plot.max.y)], Stroke::new(1.0, grid));
        let s = -secs + secs / 10.0 * k as f32;
        p.text(Pos2::new(x, g.min.y + 3.0), Align2::CENTER_TOP, format!("{s:.0}s"), FontId::proportional(10.0), TEXT_DIM);
    }
    let (lo, hi) = (-36.0, 0.0);
    let yof = |v: f32| plot.max.y - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * plot.height();
    for k in 0..=5 {
        let v = -6 * k;
        let yy = yof(v as f32);
        p.line_segment([Pos2::new(plot.min.x, yy), Pos2::new(plot.max.x, yy)], Stroke::new(1.0, grid));
        p.text(Pos2::new(plot.min.x - 4.0, yy), Align2::RIGHT_CENTER, format!("{v} LUFS"), FontId::proportional(9.5), TEXT_DIM);
    }
    let n = (secs * 10.0) as usize;
    let data = if data.len() > n { &data[data.len() - n..] } else { data };
    if data.len() > 1 {
        let pts: Vec<Pos2> = data
            .iter()
            .enumerate()
            .map(|(i, v)| Pos2::new(plot.max.x - (data.len() - 1 - i) as f32 / (n as f32 - 1.0) * plot.width(), yof(*v)))
            .collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
    }
    p.text(plot.right_bottom() + Vec2::new(-4.0, -4.0), Align2::RIGHT_BOTTOM, title, FontId::proportional(11.0), Color32::from_rgb(210, 216, 228));
}

// ---------- app state ----------

impl ProcessorApp {
    pub fn new(screenshot: Option<std::path::PathBuf>, start_page: Option<String>) -> Self {
        let shot_mode = screenshot.is_some();
        let settings = if shot_mode { AppSettings::default() } else { params::load_settings() };
        let mut st = Vec::new();
        for (i, c) in settings.stations.iter().enumerate() {
            let shared = StationShared::new(c.clone());
            let mut rt = StationRt { shared, running: None, view: MeterView::default(), history: VecDeque::new(), in_hold: -70.0, out_hold: -70.0, error: None, pushed: c.clone(), net_addrs_running: net_addrs(c) };
            if i < settings.num_stations && c.enabled {
                let preroll = if shot_mode { 30.0 } else { 0.0 };
                let src = if shot_mode { Source::TestProgram } else { Source::from_key(&c.source) };
                rt.running = Some(audio::start_offline(rt.shared.clone(), src, c.sample_rate, preroll));
            }
            st.push(rt);
        }
        let mut app = ProcessorApp {
            sel: settings.selected,
            settings,
            st,
            area: Area::Tab(Tab::Fm),
            menu: Menu::AboutPreset,
            page: 0,
            path: PathSel::Fm,
            devices: if shot_mode { DeviceList { inputs: vec![], outputs: vec![], host: "—".into() } } else { audio::list_devices() },
            host: if shot_mode { "studio-pc".into() } else { hostname() },
            mic: if shot_mode { MicStatus::NotNeeded } else { mic::status() },
            mic_timer: 0.0,
            factory: params::factory_presets(),
            user_presets: params::load_user_presets(),
            factory_undo: params::factory_undo_presets(),
            user_undo: params::load_user_undo_presets(),
            highlighted: None,
            diff: false,
            show_description: false,
            save_name: String::new(),
            confirm_overwrite: false,
            message: None,
            interfaces: if shot_mode { Vec::new() } else { audio::list_interfaces() },
            sdp_text: String::new(),
            sdp_msg: None,
            shot: screenshot.map(|path| ShotState { path, frames: 0, requested: false, done: Arc::new(Default::default()) }),
        };
        if !shot_mode {
            for i in 0..app.settings.num_stations {
                if app.settings.stations[i].enabled && app.settings.stations[i].audio_running {
                    app.start_audio(i);
                }
            }
        }
        if let Some(sp) = start_page {
            let sp = sp.to_lowercase();
            // "audio:2" opens the menu's third page
            let (sp, sub) = sp.split_once(':').map(|(a, b)| (a.to_string(), b.parse().unwrap_or(0))).unwrap_or((sp.clone(), 0));
            app.page = sub;
            let level = app.cfg().level;
            let mut cands: Vec<(Area, Menu)> = Vec::new();
            for m in processing_menus(Level::Expert, PathSel::Fm).into_iter().chain(processing_menus(Level::Basic, PathSel::Fm)) {
                cands.push((Area::Tab(Tab::Fm), m));
            }
            cands.extend(OVERVIEW_MENUS.iter().map(|m| (Area::Tab(Tab::Overview), *m)));
            cands.extend(UNDO_MENUS.iter().map(|m| (Area::Tab(Tab::Undo), *m)));
            cands.extend(MPX_MENUS.iter().map(|m| (Area::Tab(Tab::Mpx), *m)));
            if let Some((a, m)) = cands.into_iter().find(|(_, m)| m.label().to_lowercase().starts_with(&sp)) {
                app.area = a;
                app.menu = m;
                if !processing_menus(level, PathSel::Fm).contains(&m) && a == Area::Tab(Tab::Fm) {
                    let basic = processing_menus(Level::Basic, PathSel::Fm).contains(&m);
                    app.settings.stations[0].level = if basic { Level::Basic } else { Level::Expert };
                }
            }
        }
        app
    }

    fn cfg(&self) -> &StationConfig {
        &self.settings.stations[self.sel]
    }
    fn cfg_mut(&mut self) -> &mut StationConfig {
        &mut self.settings.stations[self.sel]
    }
    fn path_params(&self) -> &ProcParams {
        slot(self.cfg(), self.path).0
    }
    /// Reference for the modified cues: the loaded preset, or the backup in Diff mode.
    fn baseline(&self) -> ProcParams {
        let (_, loaded, backup) = slot(self.cfg(), self.path);
        if self.diff {
            backup.clone().unwrap_or_else(|| loaded.clone())
        } else {
            loaded.clone()
        }
    }
    fn modified(&self) -> bool {
        let (cur, loaded, _) = slot(self.cfg(), self.path);
        cur != loaded
    }
    fn menus(&self) -> Vec<Menu> {
        match self.area {
            Area::Common => vec![Menu::Common],
            Area::Client => vec![Menu::Client],
            Area::Tab(Tab::Overview) => OVERVIEW_MENUS.to_vec(),
            Area::Tab(Tab::Undo) => UNDO_MENUS.to_vec(),
            Area::Tab(Tab::Mpx) => MPX_MENUS.to_vec(),
            Area::Tab(t) => processing_menus(self.cfg().level, t.path().unwrap_or(PathSel::Fm)),
        }
    }
    fn set_area(&mut self, a: Area) {
        self.area = a;
        if let Area::Tab(t) = a {
            if let Some(p) = t.path() {
                self.path = p;
            }
        }
        let menus = self.menus();
        if !menus.contains(&self.menu) {
            self.menu = menus[0];
        }
        self.page = 0;
    }

    fn save_settings(&self) {
        if self.shot.is_none() {
            params::save_settings(&self.settings);
        }
    }

    fn start_audio(&mut self, i: usize) {
        if self.shot.is_some() {
            return;
        }
        let c = self.settings.stations[i].clone();
        if Source::from_key(&c.source) == Source::Device && self.mic == MicStatus::NotAsked {
            mic::request();
        }
        let rt = &mut self.st[i];
        rt.running = None;
        rt.shared.push(&c);
        rt.pushed = c.clone();
        match audio::start_station(rt.shared.clone(), &c) {
            Ok(r) => {
                rt.error = None;
                rt.running = Some(r);
                self.settings.stations[i].audio_running = true;
            }
            Err(e) => {
                rt.error = Some(e);
                rt.running = Some(audio::start_offline(rt.shared.clone(), Source::from_key(&c.source), c.sample_rate, 0.0));
                self.settings.stations[i].audio_running = false;
            }
        }
        self.save_settings();
    }

    fn stop_audio(&mut self, i: usize) {
        let c = self.settings.stations[i].clone();
        let rt = &mut self.st[i];
        rt.running = None;
        rt.error = None;
        if c.enabled {
            rt.running = Some(audio::start_offline(rt.shared.clone(), Source::from_key(&c.source), c.sample_rate, 0.0));
        }
        self.settings.stations[i].audio_running = false;
        self.save_settings();
    }

    fn restart(&mut self, i: usize) {
        if self.devices_running(i) {
            self.start_audio(i);
        } else {
            self.stop_audio(i);
        }
    }

    fn devices_running(&self, i: usize) -> bool {
        self.st[i].running.as_ref().is_some_and(|r| r.devices)
    }

    fn set_station_enabled(&mut self, i: usize, on: bool) {
        self.settings.stations[i].enabled = on;
        if on {
            self.stop_audio(i);
        } else {
            self.st[i].running = None;
            self.settings.stations[i].audio_running = false;
        }
        self.save_settings();
    }

    // ----- presets (per output path) -----

    fn load_preset(&mut self, pr: ProcParams) {
        let path = self.path;
        let (cur, loaded, backup) = slot_mut(self.cfg_mut(), path);
        *backup = Some(cur.clone());
        let mut pr = pr;
        if path != PathSel::Fm {
            pr.pre_emphasis = PreEmphasis::Off;
            pr.lowpass_hz = 20_000.0;
        }
        *cur = pr.clone();
        *loaded = pr;
        self.message = Some(("Preset loaded; the previous one is now the backup.".into(), false));
    }

    fn recall_backup(&mut self) {
        let path = self.path;
        let (cur, loaded, backup) = slot_mut(self.cfg_mut(), path);
        if let Some(b) = backup.take() {
            let old = std::mem::replace(cur, b);
            *loaded = cur.clone();
            *backup = Some(old);
        }
    }

    fn find_preset(&self, name: &str) -> Option<ProcParams> {
        self.user_presets.iter().find(|p| p.name == name).or_else(|| self.factory.iter().find(|p| p.name == name)).cloned()
    }

    fn save_current(&mut self, name: &str) {
        let mut pp = self.path_params().clone();
        pp.name = name.to_string();
        match params::save_user_preset(&pp) {
            Ok(_) => {
                let path = self.path;
                let (cur, loaded, _) = slot_mut(self.cfg_mut(), path);
                *cur = pp.clone();
                *loaded = pp;
                self.user_presets = params::load_user_presets();
                self.message = Some((format!("Saved \"{name}\"."), false));
            }
            Err(e) => self.message = Some((format!("Could not save the preset: {e}"), true)),
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        shot.frames += 1;
        if shot.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if shot.frames >= 120 && !shot.requested {
            shot.requested = true;
            let path = shot.path.clone();
            let done = shot.done.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.size;
                let mut buf = Vec::with_capacity(w * h * 4);
                for px in &img.pixels {
                    buf.extend_from_slice(&[px.r(), px.g(), px.b(), 255]);
                }
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8) {
                    eprintln!("screenshot failed: {e}");
                }
                done.store(true, Ordering::Relaxed);
                c2.request_repaint();
            });
        }
        ctx.request_repaint();
    }
}

impl eframe::App for ProcessorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        for rt in self.st.iter_mut() {
            rt.view.update(&rt.shared.meters, dt);
            rt.in_hold = rt.view.in_lufs_m.max(rt.in_hold - 3.0 * dt);
            rt.out_hold = rt.view.fm.lufs_m.max(rt.out_hold - 3.0 * dt);
            if let Ok(h) = rt.shared.history.lock() {
                rt.history = h.clone();
            }
        }
        self.mic_timer += dt;
        if self.mic_timer > 1.0 && self.shot.is_none() {
            self.mic_timer = 0.0;
            let before = self.mic;
            self.mic = mic::status();
            if before != MicStatus::Granted && self.mic == MicStatus::Granted {
                for i in 0..self.settings.num_stations {
                    if self.devices_running(i) && Source::from_key(&self.settings.stations[i].source) == Source::Device {
                        self.start_audio(i);
                    }
                }
            }
        }
        let menus = self.menus();
        if !menus.contains(&self.menu) {
            self.menu = menus[0];
            self.page = 0;
        }

        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(8))).show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            let gap = 5.0;
            let w = full.width();
            let h = full.height();
            let top_h = (h * 0.07).max(46.0);
            let meter_h = h * 0.19;
            let graph_h = if self.settings.show_graphs { h * 0.125 } else { 0.0 };
            let row_h = (h * 0.052).max(34.0);
            let mut y = full.min.y;
            let top = Rect::from_min_size(Pos2::new(full.min.x, y), Vec2::new(w, top_h));
            y += top_h + gap;
            let half = (w - gap) / 2.0;
            let meters_l = Rect::from_min_size(Pos2::new(full.min.x, y), Vec2::new(half, meter_h));
            let meters_r = Rect::from_min_size(Pos2::new(full.min.x + half + gap, y), Vec2::new(half, meter_h));
            y += meter_h + 2.0;
            let graph_l = Rect::from_min_size(Pos2::new(full.min.x, y), Vec2::new(half, graph_h));
            let graph_r = Rect::from_min_size(Pos2::new(full.min.x + half + gap, y), Vec2::new(half, graph_h));
            if graph_h > 0.0 {
                y += graph_h + gap;
            }
            let menu_area = Rect::from_min_size(Pos2::new(full.min.x, y), Vec2::new(w, row_h * 3.0 + 2.0 * 3.0 + 8.0));
            y += menu_area.height() + gap;
            let bottom = Rect::from_min_max(Pos2::new(full.min.x, y), full.max);

            self.top_bar(ui, top);
            self.station_meters(ui, meters_l);
            self.loudness_meters(ui, meters_r);
            if graph_h > 0.0 {
                let secs = self.settings.graph_seconds;
                let rt = &self.st[self.sel];
                let ins: Vec<f32> = rt.history.iter().map(|h| h.1).collect();
                let outs: Vec<f32> = rt.history.iter().map(|h| h.2).collect();
                loudness_graph(ui, graph_l, &ins, secs, "Loudness Graph - Input", GREEN);
                loudness_graph(ui, graph_r, &outs, secs, "Loudness Graph - Output", YELLOW);
            }
            self.menu_area(ui, menu_area, row_h);
            self.lower_area(ui, bottom);
        });

        if self.show_description {
            let name = self.highlighted.clone().unwrap_or_else(|| self.path_params().name.clone());
            let desc = self.find_preset(&name).map(|p| p.description).unwrap_or_default();
            let mut open = true;
            egui::Window::new(format!("Description — {name}")).open(&mut open).collapsible(false).resizable(false).default_width(420.0).show(&ctx, |ui| {
                ui.label(if desc.is_empty() { "No description." } else { desc.as_str() });
            });
            self.show_description = open;
        }

        let mut dirty = false;
        for i in 0..self.st.len() {
            if self.settings.stations[i] != self.st[i].pushed {
                self.st[i].shared.push(&self.settings.stations[i]);
                self.st[i].pushed = self.settings.stations[i].clone();
                dirty = true;
            }
        }
        if dirty {
            self.save_settings();
        }
        self.handle_screenshot(&ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

// ---------- top parts ----------

impl ProcessorApp {
    fn top_bar(&mut self, ui: &mut egui::Ui, r: Rect) {
        let p = ui.painter().clone();
        panel_box(&p, r);
        let inner = r.shrink(6.0);
        let h = inner.height();
        let mut x = inner.min.x;
        for k in 0..3 {
            let bh = h * (0.35 + 0.2 * k as f32);
            let bx = x + 4.0 + k as f32 * 9.0;
            let base = inner.center().y + h * 0.3;
            p.rect_filled(Rect::from_min_max(Pos2::new(bx, base - bh), Pos2::new(bx + 6.0, base)), 1, Color32::from_rgb(90, 170, 230));
        }
        p.text(Pos2::new(x + 34.0, inner.center().y), Align2::LEFT_CENTER, "AirWave", FontId::proportional(18.0), Color32::WHITE);
        x += 150.0;
        let drop_box = |ui: &mut egui::Ui, x: f32, wbox: f32, id: &str, l1: String, l2: Option<String>| -> bool {
            let arrow = Rect::from_min_size(Pos2::new(x, inner.min.y), Vec2::new(40.0, h));
            let body = Rect::from_min_size(Pos2::new(x + 42.0, inner.min.y), Vec2::new(wbox - 42.0, h));
            let a = big_button(ui, arrow, id, "▼", false, 14.0, true);
            let p = ui.painter();
            vgrad(p, body, Color32::from_rgb(52, 62, 78), Color32::from_rgb(34, 40, 52));
            p.rect_stroke(body, 0, Stroke::new(1.0, EDGE), StrokeKind::Inside);
            match l2 {
                Some(l2) => {
                    p.text(body.center() - Vec2::new(0.0, 9.0), Align2::CENTER_CENTER, l1, FontId::proportional(15.0), Color32::WHITE);
                    p.text(body.center() + Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, l2, FontId::proportional(13.0), Color32::WHITE);
                }
                None => {
                    p.text(body.center(), Align2::CENTER_CENTER, l1, FontId::proportional(15.0), Color32::WHITE);
                }
            }
            a.clicked()
        };
        let c = self.cfg().clone();
        if drop_box(ui, x, 250.0, "st_drop", c.name.clone(), Some(format!("Location: {}", c.location))) {
            self.set_area(Area::Tab(Tab::Overview));
            self.menu = Menu::StationSettings;
        }
        x += 258.0;
        if drop_box(ui, x, 220.0, "host_drop", format!("Host: {}", self.host), Some(format!("Instance: {}", self.sel + 1))) {
            self.set_area(Area::Tab(Tab::Overview));
            self.menu = Menu::AudioIo;
        }
        x += 228.0;
        let cpu: f32 = self.st.iter().map(|s| s.view.cpu_load).sum();
        if drop_box(ui, x, 210.0, "cpu_drop", format!("CPU Load: {:.0} %", cpu * 100.0), None) {
            self.set_area(Area::Tab(Tab::Overview));
            self.menu = Menu::LinkStatus;
        }
        x += 218.0;
        let menu = Rect::from_min_size(Pos2::new(x, inner.min.y), Vec2::new(80.0, h));
        if big_button(ui, menu, "menu", "Menu", self.area == Area::Tab(Tab::Overview), 15.0, true).clicked() {
            self.set_area(Area::Tab(Tab::Overview));
        }
        x += 88.0;
        let n = params::MAX_STATIONS;
        let sw = ((inner.max.x - x) / n as f32).max(30.0);
        for k in 0..n {
            let rr = Rect::from_min_size(Pos2::new(x + k as f32 * sw, inner.min.y), Vec2::new(sw, h));
            let avail = k < self.settings.num_stations;
            let resp = big_button(ui, rr, &format!("stn{k}"), &format!("{}", k + 1), k == self.sel, 16.0, avail);
            if avail && !self.settings.stations[k].enabled {
                ui.painter().text(rr.right_bottom() - Vec2::new(4.0, 2.0), Align2::RIGHT_BOTTOM, "off", FontId::proportional(9.0), TEXT_DIM);
            }
            if resp.clicked() {
                self.sel = k;
                self.settings.selected = k;
            }
            if !avail {
                resp.on_hover_text("Raise the number of stations under Common.");
            }
        }
    }

    /// The original's menu area: stations / Common / Client Audio and the station tabs on top,
    /// then every menu of the selected tab in two rows.
    fn menu_area(&mut self, ui: &mut egui::Ui, r: Rect, row_h: f32) {
        let p = ui.painter().clone();
        panel_box(&p, r);
        let inner = r.shrink(4.0);
        let gap = 2.0;
        let scroller = 26.0;
        // row 0, left group
        let left_w = inner.width() * 0.335;
        // stations in use (and the selected one), like the original; the numbers on top reach the rest
        let n_st = self.settings.num_stations;
        let sel = self.sel;
        let shown: Vec<usize> = (0..n_st).filter(|i| self.settings.stations[*i].enabled || *i == sel).take(4).collect();
        let left_items: Vec<(Area, Option<usize>, String)> = shown
            .into_iter()
            .map(|i| (Area::Tab(Tab::Fm), Some(i), self.settings.stations[i].name.clone()))
            .chain([(Area::Common, None, "Common".to_string()), (Area::Client, None, "Client Audio".to_string())])
            .collect();
        let bw = (left_w - gap * (left_items.len() as f32 - 1.0)) / left_items.len() as f32;
        for (i, (area, st, name)) in left_items.into_iter().enumerate() {
            let rr = Rect::from_min_size(Pos2::new(inner.min.x + i as f32 * (bw + gap), inner.min.y), Vec2::new(bw, row_h));
            let selected = match st {
                Some(k) => k == self.sel && matches!(self.area, Area::Tab(_)),
                None => self.area == area,
            };
            let size = if bw < 90.0 { 12.5 } else { 14.0 };
            if big_button(ui, rr, &format!("left{i}"), &name, selected, size, true).clicked() {
                match st {
                    Some(k) => {
                        self.sel = k;
                        self.settings.selected = k;
                        if !matches!(self.area, Area::Tab(_)) {
                            self.set_area(Area::Tab(Tab::Fm));
                        }
                    }
                    None => self.set_area(area),
                }
            }
        }
        // row 0, station tabs
        let tx = inner.min.x + left_w + 8.0;
        let tw = (inner.max.x - scroller - 4.0 - tx - gap * (TABS.len() as f32 - 1.0)) / TABS.len() as f32;
        for (i, t) in TABS.iter().enumerate() {
            let rr = Rect::from_min_size(Pos2::new(tx + i as f32 * (tw + gap), inner.min.y), Vec2::new(tw, row_h));
            let enabled = t.path().is_none_or(|ps| ps == PathSel::Fm || path_enabled(self.cfg(), ps)) || true;
            if big_button(ui, rr, t.label(), t.label(), self.area == Area::Tab(*t), 15.0, enabled).clicked() {
                self.set_area(Area::Tab(*t));
            }
            if let Some(ps) = t.path() {
                if !path_enabled(self.cfg(), ps) {
                    ui.painter().text(rr.right_bottom() - Vec2::new(4.0, 2.0), Align2::RIGHT_BOTTOM, "off", FontId::proportional(9.0), TEXT_DIM);
                }
            }
        }
        let grip = |p: &egui::Painter, sr: Rect| {
            vgrad(p, sr, BTN_TOP, BTN_BOT);
            for k in 0..((sr.height() / 5.0) as usize) {
                let y = sr.min.y + 3.0 + k as f32 * 5.0;
                p.line_segment([Pos2::new(sr.min.x + 5.0, y), Pos2::new(sr.max.x - 5.0, y)], Stroke::new(1.0, Color32::from_white_alpha(50)));
            }
        };
        grip(&p, Rect::from_min_size(Pos2::new(inner.max.x - scroller, inner.min.y), Vec2::new(scroller, row_h)));
        // rows 1-2: every menu of the selected tab
        let menus = self.menus();
        let per_row = menus.len().div_ceil(2).max(6);
        let y0 = inner.min.y + row_h + 4.0;
        let mw = (inner.max.x - scroller - 4.0 - inner.min.x - gap * (per_row as f32 - 1.0)) / per_row as f32;
        for (i, m) in menus.iter().enumerate() {
            let row = (i / per_row) as f32;
            let col = (i % per_row) as f32;
            let rr = Rect::from_min_size(Pos2::new(inner.min.x + col * (mw + gap), y0 + row * (row_h + gap)), Vec2::new(mw, row_h));
            let size = if m.label().len() > 13 || mw < 105.0 { 13.0 } else { 14.0 };
            if big_button(ui, rr, &format!("m_{}", m.label()), m.label(), self.menu == *m, size, true).clicked() {
                self.menu = *m;
                self.page = 0;
            }
        }
        grip(&p, Rect::from_min_size(Pos2::new(inner.max.x - scroller, y0), Vec2::new(scroller, row_h * 2.0 + gap)));
    }

    fn lower_area(&mut self, ui: &mut egui::Ui, r: Rect) {
        let p = ui.painter().clone();
        panel_box(&p, r);
        let menu = self.menu;
        let level = self.cfg().level;
        // info bar: Author and Adjustment Level (processing tabs), like the original
        let bar_h = 32.0;
        let bar = Rect::from_min_size(r.min + Vec2::new(8.0, 6.0), Vec2::new(r.width() - 16.0, bar_h));
        let processing = matches!(self.area, Area::Tab(t) if t.path().is_some());
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            if processing {
                let path = self.path;
                let protected = self.path_params().protected;
                let half = (bar.width() - 10.0) / 2.0;
                egui::Frame::new().fill(METER_BG).stroke(Stroke::new(1.0, EDGE)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                    ui.set_width(half - 20.0);
                    ui.label(RichText::new("Author:").color(TEXT_DIM));
                    let (cur, _, _) = slot_mut(&mut self.settings.stations[self.sel], path);
                    ui.add_enabled(!protected, egui::TextEdit::singleline(&mut cur.author).desired_width(half - 120.0).frame(egui::Frame::NONE));
                });
                ui.add_space(6.0);
                let mut lv = level;
                egui::ComboBox::from_id_salt("adj_level")
                    .width(half - 20.0)
                    .selected_text(RichText::new(format!("Adjustment Level: {}", lv.label())).size(14.0))
                    .show_ui(ui, |ui| {
                        for l in [Level::Basic, Level::Intermediate, Level::Expert] {
                            ui.selectable_value(&mut lv, l, l.label());
                        }
                    });
                if lv != level {
                    self.cfg_mut().level = lv;
                    self.page = 0;
                    self.save_settings();
                }
            } else {
                let title = match self.area {
                    Area::Common => "Common settings".to_string(),
                    Area::Client => "Client Audio (monitoring)".to_string(),
                    Area::Tab(Tab::Undo) => {
                        let u = &self.cfg().undo;
                        format!("{} · Undo preset: {}{}", self.cfg().name, u.name, if *u != self.cfg().undo_loaded { " (M)" } else { "" })
                    }
                    Area::Tab(t) => format!("{} · {}", self.cfg().name, t.label()),
                };
                ui.label(RichText::new(title).size(14.0).color(Color32::WHITE));
            }
        });
        let body = Rect::from_min_max(Pos2::new(r.min.x, r.min.y + bar_h + 10.0), r.max);
        let pages = menu.pages(level);
        if self.page >= pages.len().max(1) {
            self.page = 0;
        }
        let tab_w = (r.width() * 0.09).max(110.0);
        let tab_h = ((body.height() - 12.0) / pages.len().max(4) as f32).min(36.0);
        for (i, t) in pages.iter().enumerate() {
            let rr = Rect::from_min_size(Pos2::new(body.min.x + 6.0, body.min.y + 2.0 + i as f32 * (tab_h + 2.0)), Vec2::new(tab_w, tab_h));
            if big_button(ui, rr, &format!("page{i}"), t, self.page == i, 13.5, true).clicked() {
                self.page = i;
            }
        }
        if pages.is_empty() {
            let rr = Rect::from_min_size(Pos2::new(body.min.x + 6.0, body.min.y + 2.0), Vec2::new(tab_w, tab_h));
            big_button(ui, rr, "page_title", menu.label(), true, 13.5, true);
        }
        let content = Rect::from_min_max(Pos2::new(body.min.x + tab_w + 18.0, body.min.y + 2.0), body.max - Vec2::new(8.0, 6.0));
        // controls are laid out in columns like the original: four across, each filling
        // top-down and wrapping to the next column
        let gap = 8.0;
        TILE_W.with(|w| w.set(((content.width() - 3.0 * gap - 4.0) / 4.0).clamp(220.0, 380.0)));
        use Menu as M;
        let columns = !matches!(
            menu,
            M::Common | M::Client | M::Status | M::Chain | M::AudioIo | M::StationSettings | M::Display | M::LinkStatus | M::UndoPresets | M::LoadPreset | M::SavePreset | M::Protection | M::AboutPreset
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(content).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            self.banner(ui);
            let scroll_id = ("lower", menu.label(), self.page);
            if columns && self.cfg().enabled && !(processing && !path_enabled(self.cfg(), self.path)) {
                ui.spacing_mut().item_spacing = Vec2::new(gap, 6.0);
                egui::ScrollArea::horizontal().id_salt(scroll_id).auto_shrink([false, false]).show(ui, |ui| {
                    let h = ui.available_height();
                    // one column wide: the layout wraps into further columns to the right as it fills
                    let area = Rect::from_min_size(ui.cursor().min, Vec2::new(tile_w(), h));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min).with_main_wrap(true)), |ui| {
                        self.content(ui, menu);
                    });
                });
                return;
            }
            egui::ScrollArea::vertical().id_salt(scroll_id).auto_shrink([false, false]).show(ui, |ui| {
                if !self.cfg().enabled && !matches!(self.area, Area::Common) && menu != Menu::StationSettings {
                    ui.label(RichText::new(format!("{} is switched off.", self.cfg().name)).size(15.0));
                    if ui.button("Switch this station on").clicked() {
                        let s = self.sel;
                        self.set_station_enabled(s, true);
                    }
                    return;
                }
                if processing && !path_enabled(self.cfg(), self.path) {
                    ui.label(RichText::new(format!("The {} path is off for this station.", self.path.short())).size(15.0));
                    if ui.button(format!("Turn on the {} path", self.path.short())).clicked() {
                        let ps = self.path;
                        set_path_enabled(self.cfg_mut(), ps, true);
                    }
                    return;
                }
                self.content(ui, menu);
            });
        });
    }

    /// Problems worth seeing wherever you are.
    fn banner(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        let silent = self.st[i].shared.input_silent.load(Ordering::Relaxed);
        let uses_input = Source::from_key(&self.settings.stations[i].source) == Source::Device && self.devices_running(i);
        if uses_input && (silent || matches!(self.mic, MicStatus::Denied | MicStatus::Restricted)) {
            ui.horizontal_wrapped(|ui| {
                let why = match self.mic {
                    MicStatus::Denied | MicStatus::Restricted => "macOS is blocking microphone access for AirWave Processor, so the input only delivers silence.",
                    MicStatus::NotAsked => "The input delivers only silence. macOS hasn't been asked for microphone access yet.",
                    _ => "The input device delivers only silence. Check the source is playing and the right device is chosen.",
                };
                ui.label(RichText::new(format!("⚠ {why}")).color(AMBER));
                if cfg!(target_os = "macos") {
                    if self.mic == MicStatus::NotAsked && ui.button("Ask for microphone access").clicked() {
                        mic::request();
                    }
                    if ui.button("Open Privacy Settings").clicked() {
                        mic::open_settings();
                    }
                }
            });
        }
        if let Some(e) = &self.st[i].error {
            ui.label(RichText::new(format!("⚠ {e}")).color(AMBER));
        }
        if let Some((m, err)) = &self.message {
            ui.label(RichText::new(m).color(if *err { AMBER } else { GREEN }));
        }
    }
}

// ---------- lower-area content ----------

impl ProcessorApp {
    fn content(&mut self, ui: &mut egui::Ui, menu: Menu) {
        use Menu::*;
        match menu {
            Common => self.c_common(ui),
            Client => self.c_client(ui),
            Status => self.c_status(ui),
            Chain => self.c_chain(ui),
            AudioIo => self.c_audio(ui),
            AutoBalance => self.c_auto_balance(ui),
            StationSettings => self.c_station(ui),
            Display => self.c_display(ui),
            LinkStatus => self.c_link(ui),
            UndoMain | Declipper | Weighting | DetectorRatio | PeakDetector | ExpLevels | ExpRates | ExpRatios => self.c_undo(ui, menu),
            UndoPresets => self.c_undo_presets(ui),
            LoadPreset => self.c_load_preset(ui),
            SavePreset => self.c_save_preset(ui),
            Protection => self.c_protection(ui),
            AboutPreset => self.c_about_preset(ui),
            StereoGen | AutoPilot | MpxClipper | PowerLimit | Rds | MpxMeter => self.c_mpx(ui, menu),
            _ => {
                let protected = self.path_params().protected;
                if protected && menu.edits_preset() {
                    ui.label(RichText::new("This preset is protected: settings can be viewed but not changed (Preset Protection).").color(AMBER));
                }
                ui.add_enabled_ui(!(protected && menu.edits_preset()), |ui| self.c_processing(ui, menu));
            }
        }
    }

    fn c_common(&mut self, ui: &mut egui::Ui) {
        let mut n = self.settings.num_stations;
        ui.horizontal(|ui| {
            field_label(ui, "Number of Stations", false);
            ui.add(egui::Slider::new(&mut n, 1..=params::MAX_STATIONS));
        });
        if n != self.settings.num_stations {
            let old = self.settings.num_stations;
            for i in n..old {
                self.st[i].running = None;
            }
            self.settings.num_stations = n;
            for i in old..n {
                if self.settings.stations[i].enabled {
                    self.stop_audio(i);
                }
            }
            self.sel = self.sel.min(n - 1);
            self.settings.selected = self.sel;
            self.save_settings();
        }
        let running = (0..self.settings.num_stations).filter(|i| self.devices_running(*i)).count();
        egui::Grid::new("common").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
            info_row(ui, "Host", self.host.clone());
            info_row(ui, "Audio system", self.devices.host.clone());
            info_row(ui, "Microphone access", self.mic.label().into());
            info_row(ui, "Settings folder", params::config_dir().display().to_string());
            info_row(ui, "Stations on devices", format!("{running}"));
        });
        note(ui, concat!("AirWave Processor ", env!("CARGO_PKG_VERSION"), " — a cross-platform FM/HD/streaming broadcast audio processor for macOS and Linux. Not in this version: SNMP/MQTT and remote control. AES67 and Livewire streams (station input, FM and HD A outputs) are on the Audio I/O pages; there is no PTP clock and no Livewire source advertising. Licensed low-bitrate MPX codecs and watermark encoders aren't included; the app has open slots for them (an open PCM MPX-over-IP codec comes with it)."));
    }

    fn c_client(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        let c = self.settings.stations[i].clone();
        let mut on = c.monitor_on;
        let mut dev = c.monitor_device.clone();
        tog(ui, "Power", &mut on, false);
        ui.horizontal(|ui| {
            field_label(ui, "Device", false);
            let shown = dev.clone().unwrap_or_else(|| "System default".into());
            egui::ComboBox::from_id_salt("mondev").width(320.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut dev, None, "System default");
                for n in &self.devices.outputs {
                    ui.selectable_value(&mut dev, Some(n.clone()), n);
                }
            });
        });
        let mut buf = c.monitor_buffer_ms;
        {
            let s = &mut self.settings.stations[i];
            combo(ui, "patch", "Patch Point", &mut s.monitor_patch, Patch::Fm, &Patch::ALL.map(|p| (p, p.label())));
            ctl(ui, "Client Volume", &mut s.monitor_volume_db, -12.0, -60.0..=0.0, " dB", 1, false);
        }
        ctl(ui, "Audio Buffer", &mut buf, 40.0, 5.0..=500.0, " ms", 0, true);
        note(ui, "Client Audio plays any point of the chain on this computer's speakers or headphones, alongside the station's own outputs. It is set to -12 dB by default; unity is full volume.");
        if on != c.monitor_on || dev != c.monitor_device || (buf - c.monitor_buffer_ms).abs() > 0.5 {
            let s = &mut self.settings.stations[i];
            s.monitor_on = on;
            s.monitor_device = dev;
            s.monitor_buffer_ms = buf;
            if on {
                self.start_audio(i);
            } else {
                self.restart(i);
            }
        }
    }

    fn c_status(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        let v = self.st[i].view.clone();
        let c = self.cfg().clone();
        let audio_desc = self.st[i].running.as_ref().map(|r| r.desc.clone()).unwrap_or_else(|| "Stopped".into());
        ui.columns(2, |cols| {
            egui::Grid::new("st1").num_columns(2).spacing([24.0, 5.0]).show(&mut cols[0], |ui| {
                info_row(ui, "Station", c.name.clone());
                for ps in [PathSel::Fm, PathSel::A, PathSel::B, PathSel::St] {
                    if path_enabled(&c, ps) {
                        let (cur, loaded, _) = slot(&c, ps);
                        info_row(ui, &format!("{} preset", ps.short()), format!("{}{}", cur.name, if cur != loaded { " (M)" } else { "" }));
                    }
                }
                info_row(ui, "Undo", if c.undo_core && c.undo.power { c.undo.name.clone() } else { "Off".into() });
                info_row(ui, "Source", Source::from_key(&c.source).label().into());
                info_row(ui, "Audio", audio_desc);
            });
            egui::Grid::new("st2").num_columns(2).spacing([24.0, 5.0]).show(&mut cols[1], |ui| {
                info_row(ui, "Input AGC / WB AGC 1", format!("{:+.1} / {:+.1} dB", v.fm.input_agc_db, v.fm.wb1_db));
                info_row(ui, "Input loudness", format!("{:.1} LUFS", v.in_lufs_s));
                info_row(ui, "FM loudness", format!("{:.1} LUFS", v.fm.lufs_s));
                info_row(ui, "Peak modulation", format!("{:.0} %", v.mpx_pct));
                info_row(ui, "MPX power", format!("{:+.1} dBr", v.mpx_power_dbr));
                info_row(ui, "Pilot", if v.auto_pilot_mono { "off (Auto Pilot: mono)".into() } else { format!("{:.1} %", v.pilot_pct) });
                info_row(ui, "DSP load", format!("{:.1} % @ {:.0} Hz", v.cpu_load * 100.0, v.sample_rate));
            });
        });
    }

    fn c_chain(&mut self, ui: &mut egui::Ui) {
        let v = self.st[self.sel].view.clone();
        let c = self.cfg().clone();
        let p = slot(&c, self.path).0.clone();
        let pv = path_view(&v, self.path).clone();
        let act = !p.bypass;
        let max_agc = pv.band_agc_db.iter().take(pv.bands).cloned().fold(f32::MIN, f32::max);
        let blocks: Vec<(&str, bool, String)> = vec![
            ("Auto Balance", c.ab_enable, format!("{:+.1} dB", v.balance_db)),
            ("Undo", c.undo_core && c.undo.power, format!("declip {:.1} dB", v.declip_db)),
            ("Phase", act && (p.phase_rotator || p.phase_scrambler), String::new()),
            ("WB AGC 2 pre", act && p.wb2_mode == Wb2Mode::PreMultiband, format!("{:.1} dB", pv.wb2_db)),
            ("Input AGC", act && p.input_agc.enable, format!("{:+.1} dB", pv.input_agc_db)),
            ("WB AGC 1", act && p.wb1.enable, format!("{:+.1} dB", pv.wb1_db)),
            ("Solar Plexus", act && p.sp_enable, String::new()),
            ("EQ", act && p.eq_enable, String::new()),
            ("Stereo Enh", act && p.st_enable, format!("{:+.1} dB", pv.stereo_db)),
            ("Expanders", act && p.nr_enable, format!("{:.1} dB", pv.nr_db)),
            ("MB AGC/Comp/Lim", act, format!("{} bands, {:+.1}", p.mb_bands, max_agc)),
            ("WB AGC 2/3", act && (p.wb2_mode != Wb2Mode::Off || p.wb3.enable), format!("{:.1} / {:.1} dB", pv.wb2_db, pv.wb3_db)),
            ("Loudness Lim", act && p.ld_lim_enable, format!("{:.1} dB", pv.ld_lim_db)),
            ("Bass Clip", act && p.bass_clip_enable, format!("{:.1} dB", pv.bass_clip_db)),
            ("Final", act, format!("lim {:.1} / clip {:.1}", pv.final_lim_db, pv.clip_db)),
        ];
        ui.label(RichText::new(format!("Signal chain of the {} path", self.path.short())).color(TEXT_DIM));
        ui.horizontal_wrapped(|ui| {
            for (name, on, txt) in blocks {
                egui::Frame::new().fill(if on { SEL_BOT } else { Color32::from_rgb(50, 56, 66) }).stroke(Stroke::new(1.0, EDGE)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(name).strong().color(if on { Color32::WHITE } else { TEXT_DIM }));
                        ui.label(RichText::new(txt).monospace().size(10.5).color(if on { YELLOW } else { TEXT_DIM }));
                    });
                });
                ui.label(RichText::new("→").color(TEXT_DIM));
            }
        });
    }

    fn c_link(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        let rt = &self.st[i];
        let sh = &rt.shared;
        let rows = [
            ("Audio", rt.running.as_ref().map(|r| r.desc.clone()).unwrap_or_else(|| "Stopped".into())),
            ("Input frames received", format!("{}", sh.input_frames.load(Ordering::Relaxed))),
            ("Input drop-outs", format!("{}", sh.input_underruns.load(Ordering::Relaxed))),
            ("Output drop-outs (HD / Streaming / Client)", format!("{}", sh.output_underruns.load(Ordering::Relaxed))),
            ("Input signal", if sh.input_silent.load(Ordering::Relaxed) { "silence only".into() } else { "present".into() }),
            ("DSP load", format!("{:.1} % @ {:.0} Hz", rt.view.cpu_load * 100.0, rt.view.sample_rate)),
            ("Microphone access", self.mic.label().to_string()),
        ];
        egui::Grid::new("link").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
            for (k, v) in rows {
                info_row(ui, k, v);
            }
        });
        note(ui, "Link Status shows the station's audio links on this computer. Drop-outs count the times an input or output ran out of audio; steadily rising numbers mean the device's buffer is too small or the computer is overloaded.");
    }

    fn c_audio(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        match self.page {
            0 => {
                let rt = &self.st[i];
                let state = rt.running.as_ref().map(|r| r.desc.clone()).unwrap_or_else(|| "Stopped".into());
                let frames = rt.shared.input_frames.load(Ordering::Relaxed);
                let silent = rt.shared.input_silent.load(Ordering::Relaxed);
                let v = rt.view.clone();
                let running = self.devices_running(i);
                egui::Grid::new("aio").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
                    info_row(ui, "State", state);
                    info_row(ui, "Audio system", self.devices.host.clone());
                    info_row(ui, "Microphone access", self.mic.label().into());
                    info_row(ui, "Input frames received", format!("{frames}"));
                    info_row(ui, "Input signal", if silent { "Silence only".into() } else { format!("{:.1} / {:.1} dBFS peak", v.in_l, v.in_r) });
                    info_row(ui, "DSP load", format!("{:.1} %", v.cpu_load * 100.0));
                });
                let mut start = false;
                let mut stop = false;
                ui.horizontal(|ui| {
                    let label = if running { "Restart audio" } else { "Start audio" };
                    start = ui.add(egui::Button::new(RichText::new(label).strong()).fill(SEL_BOT)).clicked();
                    stop = ui.add_enabled(running, egui::Button::new("Stop audio")).clicked();
                    if ui.button("Rescan devices").clicked() {
                        self.devices = audio::list_devices();
                        self.interfaces = audio::list_interfaces();
                    }
                });
                let mut nic = self.settings.stations[i].net_interface.clone();
                ui.horizontal(|ui| {
                    field_label(ui, "Network Interface", false);
                    let shown = match self.interfaces.iter().find(|(n, _)| *n == nic) {
                        Some((n, ip)) => format!("{n}  ({ip})"),
                        None if nic.is_empty() => "System default".to_string(),
                        None => format!("{nic}  (not connected)"),
                    };
                    egui::ComboBox::from_id_salt("nic").width(320.0).selected_text(shown).show_ui(ui, |ui| {
                        ui.selectable_value(&mut nic, String::new(), "System default");
                        for (n, ip) in &self.interfaces {
                            ui.selectable_value(&mut nic, n.clone(), format!("{n}  ({ip})"));
                        }
                    });
                });
                note(ui, "This station's network streams (AES67, Livewire) are received and sent on this interface.");
                if nic != self.settings.stations[i].net_interface {
                    self.settings.stations[i].net_interface = nic;
                    self.restart(i);
                }
                if start {
                    self.start_audio(i);
                }
                if stop {
                    self.stop_audio(i);
                }
            }
            1 => {
                let c = self.settings.stations[i].clone();
                let mut src = Source::from_key(&c.source);
                ui.horizontal(|ui| {
                    field_label(ui, "Input Source", false);
                    for s in [Source::Device, Source::Aes67, Source::TestProgram, Source::Silence] {
                        ui.selectable_value(&mut src, s, s.label());
                    }
                });
                let mut dev = c.input_device.clone();
                ui.horizontal(|ui| {
                    field_label(ui, "Input Device", false);
                    let shown = dev.clone().unwrap_or_else(|| "System default".into());
                    egui::ComboBox::from_id_salt("indev").width(320.0).selected_text(shown).show_ui(ui, |ui| {
                        ui.selectable_value(&mut dev, None, "System default");
                        for n in &self.devices.inputs {
                            ui.selectable_value(&mut dev, Some(n.clone()), n);
                        }
                    });
                });
                {
                    let base = StationConfig::default();
                    let s = &mut self.settings.stations[i];
                    ctl(ui, "Input Gain", &mut s.input_gain_db, base.input_gain_db, -18.0..=18.0, " dB", 1, false);
                    ctl(ui, "Input Balance (R vs L)", &mut s.input_balance_db, base.input_balance_db, -6.0..=6.0, " dB", 1, false);
                }
                if cfg!(target_os = "macos") {
                    ui.horizontal(|ui| {
                        field_label(ui, "Microphone access", false);
                        ui.label(RichText::new(self.mic.label()).color(if self.mic == MicStatus::Granted { GREEN } else { AMBER }));
                        if self.mic == MicStatus::NotAsked && ui.button("Ask now").clicked() {
                            mic::request();
                        }
                        if matches!(self.mic, MicStatus::Denied | MicStatus::Restricted) && ui.button("Open Privacy Settings").clicked() {
                            mic::open_settings();
                        }
                    });
                }
                let mut addr_done = false;
                let mut format_changed = false;
                if src == Source::Aes67 {
                    addr_done = addr_field(ui, "Stream (address:port or Livewire channel)", &mut self.settings.stations[i].aes67_in_addr);
                    let s = self.settings.stations[i].clone();
                    stream_line(ui, &s.aes67_in_addr, |a| format!(": {}", audio::format_label(&audio::input_format(&s, a.livewire.is_some()))));
                    let sh = &self.st[i].shared;
                    ui.label(format!("Packets received: {}   refused: {}", sh.aes67_rx_packets.load(Ordering::Relaxed), sh.aes67_rx_dropped.load(Ordering::Relaxed)));
                    let base = StationConfig::default();
                    let standard = (s.aes67_in_rate, s.aes67_in_channels, s.aes67_in_16bit) == (base.aes67_in_rate, base.aes67_in_channels, base.aes67_in_16bit);
                    let mut use_sdp = false;
                    ui.horizontal(|ui| {
                        field_label(ui, "Stream Description (SDP)", false);
                        if ui.button("Load file…").clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("SDP", &["sdp", "txt"]).pick_file() {
                                match std::fs::read_to_string(&f) {
                                    Ok(t) => {
                                        self.sdp_text = t;
                                        use_sdp = true;
                                    }
                                    Err(e) => self.sdp_msg = Some((format!("Could not read {}: {e}", f.display()), true)),
                                }
                            }
                        }
                        use_sdp |= ui.add_enabled(!self.sdp_text.trim().is_empty(), egui::Button::new("Use pasted text")).clicked();
                        if !standard && ui.button("Back to 24-bit, 48 kHz, stereo").clicked() {
                            let st = &mut self.settings.stations[i];
                            (st.aes67_in_rate, st.aes67_in_channels, st.aes67_in_16bit) = (base.aes67_in_rate, base.aes67_in_channels, base.aes67_in_16bit);
                            self.sdp_msg = None;
                            format_changed = true;
                        }
                    });
                    ui.add(egui::TextEdit::multiline(&mut self.sdp_text).font(egui::TextStyle::Monospace).desired_rows(4).desired_width(440.0).hint_text("Paste the sender's SDP text here"));
                    if use_sdp {
                        match audio::apply_input_sdp(&mut self.settings.stations[i], &self.sdp_text) {
                            Ok(m) => {
                                self.sdp_msg = Some((m, false));
                                format_changed = true;
                            }
                            Err(e) => self.sdp_msg = Some((e, true)),
                        }
                    }
                    if let Some((m, err)) = &self.sdp_msg {
                        ui.label(RichText::new(m).color(if *err { AMBER } else { GREEN }));
                    }
                    note(ui, "Receives an AES67 stream (multicast, or sent straight to this computer) or a Livewire channel. Type the address, or load the sender's SDP to set the address and format together. There is no PTP clock: the input follows the sender's rate with a small buffer.");
                }
                note(ui, "Choosing an input device or network stream starts audio for this station. Any sample rate works: the input is converted to the station's rate.");
                let new_src = src.key().to_string();
                let addrs = net_addrs(&self.settings.stations[i]);
                let addr_changed = addr_done && addrs != self.st[i].net_addrs_running;
                if new_src != c.source || dev != c.input_device || addr_changed || format_changed {
                    self.settings.stations[i].source = new_src;
                    self.settings.stations[i].input_device = dev;
                    self.st[i].net_addrs_running = addrs;
                    if matches!(src, Source::Device | Source::Aes67) {
                        self.start_audio(i);
                    } else {
                        self.restart(i);
                    }
                }
            }
            2 => {
                let c = self.settings.stations[i].clone();
                let mut dev = c.fm_output_device.clone();
                ui.horizontal(|ui| {
                    field_label(ui, "FM Output Device", false);
                    let shown = dev.clone().unwrap_or_else(|| "System default".into());
                    egui::ComboBox::from_id_salt("fmdev").width(320.0).selected_text(shown).show_ui(ui, |ui| {
                        ui.selectable_value(&mut dev, None, "System default");
                        ui.selectable_value(&mut dev, Some(NO_DEVICE.to_string()), "(none: meters only)");
                        for n in &self.devices.outputs {
                            ui.selectable_value(&mut dev, Some(n.clone()), n);
                        }
                    });
                });
                let mut rate = c.sample_rate;
                ui.horizontal(|ui| {
                    field_label(ui, "Sample Rate", false);
                    for r in [44_100u32, 48_000, 96_000, 192_000] {
                        ui.selectable_value(&mut rate, r, format!("{r}"));
                    }
                });
                {
                    let s = &mut self.settings.stations[i];
                    combo(ui, "fmmode", "FM Output", &mut s.fm_output_mode, FmOutputMode::Monitor, &[
                        (FmOutputMode::Monitor, FmOutputMode::Monitor.label()),
                        (FmOutputMode::PreEmphasized, FmOutputMode::PreEmphasized.label()),
                        (FmOutputMode::Mpx, FmOutputMode::Mpx.label()),
                    ]);
                    ctl(ui, "FM Output Level", &mut s.fm_output_level_db, -1.0, -24.0..=0.0, " dBFS", 1, false);
                    if s.fm_output_mode == FmOutputMode::Mpx && rate < 192_000 {
                        ui.label(RichText::new("The composite (MPX) output needs 192 kHz; choose 192000 above and an output that supports it.").color(AMBER));
                    }
                }
                group(ui, "MPX over Network");
                let (mut net, mut addr, mut b16) = (c.mpx_net, c.mpx_net_addr.clone(), c.mpx_net_16bit);
                tog(ui, "Send MPX", &mut net, false);
                let mut addr_done = addr_field(ui, "Destination (host:port)", &mut addr);
                combo(ui, "mpxbits", "Format", &mut b16, false, &[(false, "24-bit PCM (4.7 Mbit/s)"), (true, "16-bit PCM (3.1 Mbit/s)")]);
                if c.mpx_net {
                    let sh = &self.st[i].shared;
                    ui.label(format!("Packets sent: {}   not sent: {}", sh.mpx_net_packets.load(Ordering::Relaxed), sh.mpx_net_errors.load(Ordering::Relaxed)));
                    if rate < 192_000 {
                        ui.label(RichText::new("MPX over network needs 192 kHz; choose 192000 above. With no 192 kHz sound card, set the FM Output Device to (none).").color(AMBER));
                    }
                }
                note(ui, "Sends the composite as numbered PCM packets with a checksum by UDP (the open format in mpx_transport.rs). The receiver must speak the same format; licensed low-bitrate MPX codecs aren't included.");
                self.settings.stations[i].mpx_net_addr = addr;
                group(ui, "AES67 / Livewire Output");
                let mut a67 = c.aes67_fm_out;
                tog(ui, "Send FM Output to Network", &mut a67, false);
                addr_done |= addr_field(ui, "Destination (address:port or Livewire channel)", &mut self.settings.stations[i].aes67_fm_addr);
                stream_line(ui, &self.settings.stations[i].aes67_fm_addr, |a| if a.livewire.is_some() { ": 5 ms packets".into() } else { ": 1 ms packets".into() });
                if c.aes67_fm_out || c.aes67_hd_out {
                    let sh = &self.st[i].shared;
                    ui.label(format!("Packets sent: {}   not sent: {}", sh.aes67_tx_packets.load(Ordering::Relaxed), sh.aes67_tx_errors.load(Ordering::Relaxed)));
                }
                if c.aes67_fm_out && self.devices_running(i) {
                    if let Some(e) = sdp_export(ui, &self.st[i].shared, "FM") {
                        self.message = Some((e, true));
                    }
                }
                note(ui, "Sends what the FM output carries as a 24-bit stereo stream at 48 kHz (station rates of 96 and 192 kHz are converted; 44.1 kHz is sent as it is). A Livewire channel number sends a Livewire standard stream. Multicast streams are announced with SAP; Livewire devices need the channel number typed in. There is no PTP clock.");
                let addrs = net_addrs(&self.settings.stations[i]);
                let addr_changed = addr_done && addrs != self.st[i].net_addrs_running;
                if dev != c.fm_output_device || rate != c.sample_rate || net != c.mpx_net || b16 != c.mpx_net_16bit || a67 != c.aes67_fm_out || addr_changed {
                    self.settings.stations[i].aes67_fm_out = a67;
                    self.st[i].net_addrs_running = addrs;
                    self.settings.stations[i].fm_output_device = dev;
                    self.settings.stations[i].sample_rate = rate;
                    self.settings.stations[i].mpx_net = net;
                    self.settings.stations[i].mpx_net_16bit = b16;
                    self.restart(i);
                }
            }
            _ => {
                let c = self.settings.stations[i].clone();
                let mut changed = false;
                let mut hd_dev = c.hd_output_device.clone();
                let mut extra_dev = [c.extra[0].output_device.clone(), c.extra[1].output_device.clone()];
                let outputs = self.devices.outputs.clone();
                let pick = |ui: &mut egui::Ui, id: &str, label: &str, dev: &mut Option<String>| {
                    ui.horizontal(|ui| {
                        field_label(ui, label, false);
                        let shown = dev.clone().unwrap_or_else(|| "(none)".into());
                        egui::ComboBox::from_id_salt(id).width(320.0).selected_text(shown).show_ui(ui, |ui| {
                            ui.selectable_value(dev, None, "(none)");
                            for n in &outputs {
                                ui.selectable_value(dev, Some(n.clone()), n);
                            }
                        });
                    });
                };
                let mut hd_on = c.hd_core;
                tog(ui, "HD A path", &mut hd_on, false);
                pick(ui, "hddev", "HD A Output Device", &mut hd_dev);
                {
                    let s = &mut self.settings.stations[i];
                    ctl(ui, "HD A Output Level", &mut s.hd_output_level_db, -1.0, -24.0..=0.0, " dBFS", 1, false);
                }
                let mut hd67 = c.aes67_hd_out;
                tog(ui, "Send HD A to Network", &mut hd67, false);
                let hd_addr_done = addr_field(ui, "Destination (address:port or Livewire channel)", &mut self.settings.stations[i].aes67_hd_addr);
                stream_line(ui, &self.settings.stations[i].aes67_hd_addr, |a| if a.livewire.is_some() { ": 5 ms packets".into() } else { ": 1 ms packets".into() });
                if c.aes67_hd_out && self.devices_running(i) {
                    if let Some(e) = sdp_export(ui, &self.st[i].shared, "HD A") {
                        self.message = Some((e, true));
                    }
                }
                let addrs = net_addrs(&self.settings.stations[i]);
                if hd67 != c.aes67_hd_out || (hd_addr_done && addrs != self.st[i].net_addrs_running) {
                    self.settings.stations[i].aes67_hd_out = hd67;
                    self.st[i].net_addrs_running = addrs;
                    changed = true;
                }
                let mut ex_on = [c.extra[0].enabled, c.extra[1].enabled];
                for k in 0..2 {
                    let name = if k == 0 { "HD B" } else { "Streaming" };
                    ui.separator();
                    tog(ui, &format!("{name} path"), &mut ex_on[k], false);
                    pick(ui, &format!("exdev{k}"), &format!("{name} Output Device"), &mut extra_dev[k]);
                    let s = &mut self.settings.stations[i];
                    ctl(ui, &format!("{name} Output Level"), &mut s.extra[k].level_db, -1.0, -24.0..=0.0, " dBFS", 1, false);
                }
                note(ui, "Each HD/streaming path has its own preset (tabs A, B and Streaming) and shares the input and Undo with FM.");
                let s = &mut self.settings.stations[i];
                if hd_on != c.hd_core || hd_dev != c.hd_output_device {
                    s.hd_core = hd_on;
                    s.hd_output_device = hd_dev;
                    changed = true;
                }
                for k in 0..2 {
                    if ex_on[k] != c.extra[k].enabled || extra_dev[k] != c.extra[k].output_device {
                        s.extra[k].enabled = ex_on[k];
                        s.extra[k].output_device = extra_dev[k].clone();
                        changed = true;
                    }
                }
                if changed {
                    self.restart(i);
                }
            }
        }
    }

    fn c_auto_balance(&mut self, ui: &mut egui::Ui) {
        let v = self.st[self.sel].view.clone();
        let b = StationConfig::default();
        let s = self.cfg_mut();
        tog(ui, "Auto Balance", &mut s.ab_enable, b.ab_enable);
        ctl(ui, "Range", &mut s.ab_range_db, b.ab_range_db, 0.0..=12.0, " dB", 1, false);
        combo(ui, "abint", "Integration Time", &mut s.ab_integration_s, b.ab_integration_s, &[(3.0, "3 s"), (10.0, "10 s"), (30.0, "30 s"), (60.0, "60 s")]);
        combo(ui, "chloss", "Channel Loss Timeout", &mut s.channel_loss_s, b.channel_loss_s, &[(0.0, "Off"), (3.0, "3 s"), (10.0, "10 s"), (30.0, "30 s"), (60.0, "60 s")]);
        ui.label(format!("Balance correction now: {:+.1} dB on the left (the right gets the opposite)", v.balance_db));
        note(ui, "Auto Balance evens out left and right BS.1770 loudness while both are above -50 LUFS. Channel Loss copies the live channel into one that sits 18 dB or more below the other for the timeout.");
    }

    fn c_station(&mut self, ui: &mut egui::Ui) {
        let i = self.sel;
        let b = StationConfig::default();
        let mut enabled = self.settings.stations[i].enabled;
        tog(ui, "Station On", &mut enabled, true);
        if enabled != self.settings.stations[i].enabled {
            self.set_station_enabled(i, enabled);
        }
        let s = &mut self.settings.stations[i];
        ui.horizontal(|ui| {
            field_label(ui, "Station Name", false);
            ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(240.0));
        });
        ui.horizontal(|ui| {
            field_label(ui, "Location", false);
            ui.add(egui::TextEdit::singleline(&mut s.location).desired_width(240.0));
        });
        tog(ui, "FM core", &mut s.fm_core, b.fm_core);
        tog(ui, "HD A core", &mut s.hd_core, b.hd_core);
        tog(ui, "HD B core", &mut s.extra[0].enabled, false);
        tog(ui, "Streaming core", &mut s.extra[1].enabled, false);
        tog(ui, "Undo", &mut s.undo_core, b.undo_core);
        tog(ui, "Stereo Generator (MPX)", &mut s.stereo_gen, b.stereo_gen);
        note(ui, "Not in this version: input mixer, AM core, bundled watermark encoders (a licensed encoder plugs into the station's watermark slot).");
    }

    fn c_display(&mut self, ui: &mut egui::Ui) {
        let mut show = self.settings.show_graphs;
        tog(ui, "Loudness Graphs", &mut show, true);
        let mut secs = self.settings.graph_seconds;
        combo(ui, "gsecs", "Graph Length", &mut secs, 30.0, &[(30.0, "30 seconds"), (60.0, "60 seconds")]);
        let mut level = self.cfg().level;
        combo(ui, "lvl", "Adjustment Level", &mut level, Level::Intermediate, &[Level::Basic, Level::Intermediate, Level::Expert].map(|l| (l, l.label())));
        if show != self.settings.show_graphs || secs != self.settings.graph_seconds || level != self.cfg().level {
            self.settings.show_graphs = show;
            self.settings.graph_seconds = secs;
            self.cfg_mut().level = level;
            self.save_settings();
        }
    }

    // ----- MPX (stereo generator) -----

    fn c_mpx(&mut self, ui: &mut egui::Ui, menu: Menu) {
        let v = self.st[self.sel].view.clone();
        let b = StationConfig::default();
        let page = self.page;
        let s = self.cfg_mut();
        if !s.stereo_gen {
            ui.label(RichText::new("The stereo generator is off (Overview → Station Settings).").color(AMBER));
        }
        match menu {
            Menu::StereoGen => {
                tog(ui, "Stereo", &mut s.stereo, b.stereo);
                ctl(ui, "Pilot Level", &mut s.pilot_pct, b.pilot_pct, 0.0..=crate::mpx::PILOT_MAX_PCT, " %", 1, false);
                ctl(ui, "De-mod Clip Threshold", &mut s.demod_clip_pct, b.demod_clip_pct, 100.0..=crate::mpx::DEMOD_CLIP_MAX_PCT, " %", 0, false);
                // the program offers Off and 60..140 Hz in 20 Hz steps
                let mut mb: u32 = if s.mono_bass { s.mono_bass_hz.round() as u32 } else { 0 };
                let base_mb: u32 = if b.mono_bass { b.mono_bass_hz.round() as u32 } else { 0 };
                combo(ui, "mono_bass", "Mono Bass", &mut mb, base_mb, &[(0, "Off"), (60, "60 Hz"), (80, "80 Hz"), (100, "100 Hz"), (120, "120 Hz"), (140, "140 Hz")]);
                s.mono_bass = mb != 0;
                if mb != 0 {
                    s.mono_bass_hz = mb as f32;
                }
                tog(ui, "RF Bandwidth Controller", &mut s.rf_bw_ctrl, b.rf_bw_ctrl);
                ctl(ui, "Output Delay", &mut s.mpx_out_delay_ms, b.mpx_out_delay_ms, 0.0..=1000.0, " ms", 1, false);
                note(ui, "19 kHz pilot; L-R on 38 kHz at twice the pilot phase; RDS on 57 kHz at three times. The composite is built at 192 kHz (Overview → Audio I/O → FM Output); at lower rates it is metered only.");
            }
            Menu::AutoPilot => {
                tog(ui, "Auto Pilot", &mut s.auto_pilot, b.auto_pilot);
                ctl(ui, "Stereo Sense", &mut s.auto_pilot_sense_db, b.auto_pilot_sense_db, -20.0..=100.0, "", 0, false);
                tog(ui, "Maximize Mono Headroom", &mut s.auto_pilot_mono_headroom, b.auto_pilot_mono_headroom);
                ui.label(format!("Status: {}", if !s.auto_pilot { "Disabled" } else if v.auto_pilot_mono { "Mono" } else { "Stereo" }));
                note(ui, "Auto Pilot turns the pilot off while the programme is mono and gives that space to the audio when Maximize Mono Headroom is on.");
            }
            Menu::MpxClipper => {
                tog(ui, "MPX Clipper", &mut s.mpx_clipper, b.mpx_clipper);
                ctl(ui, "MPX Lows", &mut s.mpx_clip_lows_db, b.mpx_clip_lows_db, -6.0..=6.0, " dB", 1, false);
                ctl(ui, "MPX Highs", &mut s.mpx_clip_highs_db, b.mpx_clip_highs_db, -6.0..=6.0, " dB", 1, false);
                ui.label(format!("Peak modulation: {:.0} %", v.mpx_pct));
                note(ui, "The MPX clipper drives the composite's lows and highs (split at 2.2 kHz) into a composite clipper ahead of pilot and RDS. It works on the 192 kHz composite output.");
            }
            Menu::PowerLimit => {
                tog(ui, "Power Limit (BS.412)", &mut s.power_limit, b.power_limit);
                // program's control table (sub_141364480): mpx_power_limit in tenths of a dB, -30..90
                ctl(ui, "MPX Power Limit", &mut s.power_limit_dbr, b.power_limit_dbr, MPX_POWER_LIMIT_MIN_DBR..=MPX_POWER_LIMIT_MAX_DBR, " dBr", 1, false);
                egui::Grid::new("pw").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
                    info_row(ui, "MPX power (60 s)", format!("{:+.1} dBr", v.mpx_power_dbr));
                    info_row(ui, "Power limiting", format!("{:.1} dB", v.power_lim_db));
                });
                note(ui, "Keeps the composite's 60-second power at or below the limit, as ITU-R BS.412 requires in some countries.");
            }
            Menu::Rds => {
                let r = &mut s.rds;
                let br = b.rds;
                if page == 0 {
                    tog(ui, "RDS Encoder", &mut r.enable, br.enable);
                    ui.horizontal(|ui| {
                        field_label(ui, "PI code (hex)", r.pi != br.pi);
                        ui.add(egui::TextEdit::singleline(&mut r.pi).char_limit(4).desired_width(60.0));
                    });
                    let mut pty = r.pty as f32;
                    ctl(ui, "Programme Type (PTY)", &mut pty, br.pty as f32, 0.0..=31.0, "", 0, false);
                    r.pty = pty.round() as u8;
                    tog(ui, "Traffic Programme (TP)", &mut r.tp, br.tp);
                    tog(ui, "Traffic Announcement (TA)", &mut r.ta, br.ta);
                    tog(ui, "Music (M/S)", &mut r.music, br.music);
                    ctl(ui, "RDS Level", &mut r.injection_pct, br.injection_pct, 0.0..=crate::mpx::RDS_LEVEL_MAX_PCT, " %", 1, false);
                } else {
                    ui.horizontal(|ui| {
                        field_label(ui, "PS (station name)", r.ps != br.ps);
                        ui.add(egui::TextEdit::singleline(&mut r.ps).char_limit(8).desired_width(100.0));
                    });
                    ui.horizontal(|ui| {
                        field_label(ui, "RadioText", r.rt != br.rt);
                        ui.add(egui::TextEdit::singleline(&mut r.rt).char_limit(64).desired_width(420.0));
                    });
                    note(ui, "PS goes out in group 0A and RadioText in group 2A, 1187.5 bit/s on 57 kHz.");
                }
            }
            _ => {
                egui::Grid::new("mpxm").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Peak Modulation").color(TEXT_DIM));
                    ui.label(RichText::new(format!("{:.0} %", v.mpx_pct)).monospace().size(20.0));
                    ui.end_row();
                    ui.label(RichText::new("Pilot Level").color(TEXT_DIM));
                    ui.label(RichText::new(format!("{:.1} %", v.pilot_pct)).monospace().size(20.0));
                    ui.end_row();
                    ui.label(RichText::new("MPX Power").color(TEXT_DIM));
                    ui.label(RichText::new(format!("{:+.1} dBr", v.mpx_power_dbr)).monospace().size(20.0));
                    ui.end_row();
                });
            }
        }
    }

    // ----- Undo -----

    fn c_undo(&mut self, ui: &mut egui::Ui, menu: Menu) {
        let v = self.st[self.sel].view.clone();
        if !self.cfg().undo_core {
            ui.label("Undo is off for this station (Overview → Station Settings).");
            if ui.button("Turn Undo on").clicked() {
                self.cfg_mut().undo_core = true;
            }
            return;
        }
        let base = self.cfg().undo_loaded.clone();
        let sel = self.sel;
        let u = &mut self.settings.stations[sel].undo;
        let bands = |ui: &mut egui::Ui, label: &str, vals: &mut [f32; UNDO_BANDS], basev: &[f32; UNDO_BANDS], range: std::ops::RangeInclusive<f32>, suffix: &str, log: bool| {
            group(ui, label);
            for k in 0..UNDO_BANDS {
                ctl(ui, &format!("Band {}", k + 1), &mut vals[k], basev[k], range.clone(), suffix, 1, log);
            }
        };
        match menu {
            Menu::UndoMain => {
                tog(ui, "Power", &mut u.power, base.power);
                tog(ui, "Bypass", &mut u.bypass, base.bypass);
                tog(ui, "Enable Declipper", &mut u.declip_enable, base.declip_enable);
                tog(ui, "Enable Expander", &mut u.exp_enable, base.exp_enable);
                ui.label(format!("Expander gain by band: {}", v.undo_db.iter().map(|g| format!("{g:+.1}")).collect::<Vec<_>>().join("  ")));
                note(ui, "Undo restores clipped peaks and dynamic range lost in mastering. Power off removes it from the path; Bypass keeps it measuring but passes audio unchanged.");
            }
            Menu::Declipper => {
                ctl(ui, "Declip Level", &mut u.declip_level, base.declip_level, 0.0..=10.0, "", 1, false);
                ui.label(format!("Peak restoration now: {:.1} dB", v.declip_db));
                note(ui, "5 is normal. The declipper only acts on flat-topped (clipped) peaks.");
            }
            Menu::Weighting => {
                for i in 0..UNDO_BANDS {
                    group(ui, &format!("Expander band {} listens to", i + 1));
                    for j in 0..UNDO_BANDS {
                        ctl(ui, &format!("Detector {}", j + 1), &mut u.weights[i][j], base.weights[i][j], 0.0..=100.0, "", 0, false);
                    }
                }
            }
            Menu::DetectorRatio => {
                ctl(ui, "Ratio Attack", &mut u.ratio_attack, base.ratio_attack, 1.0..=100.0, "", 0, false);
                ctl(ui, "Ratio Release", &mut u.ratio_release, base.ratio_release, 1.0..=100.0, "", 0, false);
                bands(ui, "Expansion Start (crest)", &mut u.exp_start_db, &base.exp_start_db, 0.0..=20.0, " dB", false);
                bands(ui, "Transition Width", &mut u.transition_db, &base.transition_db, 0.5..=12.0, " dB", false);
            }
            Menu::PeakDetector => {
                bands(ui, "Attack", &mut u.peak_attack_ms, &base.peak_attack_ms, 0.5..=100.0, " ms", true);
                bands(ui, "Release", &mut u.peak_release_ms, &base.peak_release_ms, 50.0..=5000.0, " ms", true);
            }
            Menu::ExpLevels => {
                bands(ui, "Relative Threshold", &mut u.rel_threshold_db, &base.rel_threshold_db, -24.0..=0.0, " dB", false);
                bands(ui, "Band < WB Distance Limit", &mut u.wb_distance_db, &base.wb_distance_db, -24.0..=0.0, " dB", false);
                bands(ui, "Maximum Gain", &mut u.max_gain_db, &base.max_gain_db, 0.0..=12.0, " dB", false);
            }
            Menu::ExpRates => {
                bands(ui, "Expander Attack", &mut u.exp_attack_ms, &base.exp_attack_ms, 1.0..=500.0, " ms", true);
                bands(ui, "Expander Release", &mut u.exp_release_ms, &base.exp_release_ms, 10.0..=3000.0, " ms", true);
            }
            Menu::ExpRatios => {
                bands(ui, "Minimum Ratio", &mut u.min_ratio, &base.min_ratio, 1.0..=4.0, ":1", false);
                bands(ui, "Maximum Ratio", &mut u.max_ratio, &base.max_ratio, 1.0..=4.0, ":1", false);
            }
            _ => {}
        }
    }

    fn c_undo_presets(&mut self, ui: &mut egui::Ui) {
        let mut load = None;
        group(ui, "Factory");
        for p in self.factory_undo.iter() {
            if ui.add(egui::Button::new(RichText::new(&p.name).color(Color32::WHITE)).min_size(Vec2::new(200.0, 22.0))).clicked() {
                load = Some(p.clone());
            }
        }
        group(ui, "User");
        for p in self.user_undo.iter() {
            if ui.add(egui::Button::new(RichText::new(&p.name).color(YELLOW)).min_size(Vec2::new(200.0, 22.0))).clicked() {
                load = Some(p.clone());
            }
        }
        let mut save = false;
        ui.horizontal(|ui| {
            field_label(ui, "Save as", false);
            ui.add(egui::TextEdit::singleline(&mut self.save_name).hint_text("Undo preset name").desired_width(200.0));
            save = ui.add_enabled(!self.save_name.trim().is_empty(), egui::Button::new("Save")).clicked();
        });
        if save {
            let mut pp = self.cfg().undo.clone();
            pp.name = self.save_name.trim().to_string();
            match params::save_user_undo_preset(&pp) {
                Ok(_) => {
                    self.cfg_mut().undo = pp.clone();
                    self.cfg_mut().undo_loaded = pp;
                    self.user_undo = params::load_user_undo_presets();
                    self.message = Some(("Undo preset saved.".into(), false));
                }
                Err(e) => self.message = Some((format!("Could not save: {e}"), true)),
            }
        }
        if let Some(p) = load {
            let s = self.cfg_mut();
            s.undo = p.clone();
            s.undo_loaded = p;
        }
    }

    // ----- presets -----

    fn c_load_preset(&mut self, ui: &mut egui::Ui) {
        let path_name = self.path.short();
        let cur = self.path_params().clone();
        let modified = self.modified();
        let backup = slot(self.cfg(), self.path).2.clone();
        let all: Vec<(ProcParams, bool)> = self.factory.iter().map(|p| (p.clone(), false)).chain(self.user_presets.iter().map(|p| (p.clone(), true))).collect();
        let mut load: Option<ProcParams> = None;
        let mut recall = false;
        let mut load_from = false;
        let mut delete = false;
        let mut load_hl = false;
        let mut new_hl: Option<String> = None;
        let mut toggle_diff = false;
        let mut describe = false;
        let hl = self.highlighted.clone();
        let is_user = hl.as_ref().is_some_and(|n| self.user_presets.iter().any(|p| &p.name == n));
        let diff = self.diff;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("cur").num_columns(2).spacing([16.0, 5.0]).show(ui, |ui| {
                ui.label(RichText::new(format!("Current ({path_name})")).color(TEXT_DIM));
                ui.label(RichText::new(format!("{}{}", cur.name, if modified { " (M)" } else { "" })).strong().size(15.0).color(if modified { MODIFIED } else { Color32::WHITE }));
                ui.end_row();
                ui.label(RichText::new("Backup").color(TEXT_DIM));
                ui.label(backup.as_ref().map(|b| b.name.clone()).unwrap_or_else(|| "—".into()));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                recall = ui.add_enabled(backup.is_some(), egui::Button::new("Recall Backup")).on_hover_text("Swap current and backup for an A/B comparison").clicked();
                load_hl = ui.add_enabled(hl.is_some(), egui::Button::new("Load")).clicked();
                describe = ui.button("Description").clicked();
                toggle_diff = ui.selectable_label(diff, "Diff Preset").on_hover_text("Mark settings that differ from the backup").clicked();
                load_from = ui.button("Load from…").clicked();
                delete = ui.add_enabled(is_user, egui::Button::new("Delete preset")).clicked();
            });
            note(ui, "Click to highlight, double-click to put on air. Factory presets are white, your presets yellow.");
            let ui = &mut cols[1];
            egui::Frame::new().fill(METER_BG).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (p, user) in &all {
                    let is_hl = hl.as_deref() == Some(p.name.as_str());
                    let on_air = p.name == cur.name;
                    let txt = RichText::new(format!("{}{}{}", p.name, if p.protected { "  🔒" } else { "" }, if on_air { "  ◀ on air" } else { "" })).color(if *user { YELLOW } else { Color32::WHITE });
                    let r = ui.add(egui::Button::new(txt).selected(is_hl).fill(Color32::TRANSPARENT).min_size(Vec2::new(ui.available_width(), 20.0)));
                    if r.clicked() {
                        new_hl = Some(p.name.clone());
                    }
                    if r.double_clicked() {
                        load = Some(p.clone());
                    }
                }
            });
        });
        if let Some(n) = new_hl {
            self.highlighted = Some(n);
        }
        if toggle_diff {
            self.diff = !self.diff;
        }
        if describe {
            self.show_description = true;
        }
        if load_hl {
            load = hl.as_ref().and_then(|n| self.find_preset(n));
        }
        if load_from {
            if let Some(f) = rfd::FileDialog::new().add_filter("Preset", &["json"]).pick_file() {
                match params::load_preset_file(&f) {
                    Ok(p) => load = Some(p),
                    Err(e) => self.message = Some((e, true)),
                }
            }
        }
        if delete {
            if let Some(n) = self.highlighted.take() {
                match params::delete_user_preset(&n) {
                    Ok(_) => self.message = Some((format!("Deleted \"{n}\"."), false)),
                    Err(e) => self.message = Some((format!("Could not delete: {e}"), true)),
                }
                self.user_presets = params::load_user_presets();
            }
        }
        if recall {
            self.recall_backup();
        }
        if let Some(p) = load {
            self.load_preset(p);
        }
    }

    fn c_save_preset(&mut self, ui: &mut egui::Ui) {
        let cur = self.path_params().clone();
        if self.save_name.is_empty() {
            self.save_name = cur.name.clone();
        }
        ui.horizontal(|ui| {
            field_label(ui, "Name", false);
            ui.add(egui::TextEdit::singleline(&mut self.save_name).desired_width(240.0));
        });
        {
            let path = self.path;
            let (p, _, _) = slot_mut(self.cfg_mut(), path);
            ui.horizontal(|ui| {
                field_label(ui, "Description", false);
                ui.add(egui::TextEdit::multiline(&mut p.description).desired_width(420.0).desired_rows(2));
            });
        }
        let name = self.save_name.trim().to_string();
        let is_factory = self.factory.iter().any(|p| p.name == name);
        let existing = self.user_presets.iter().find(|p| p.name == name).cloned();
        let target_protected = existing.as_ref().is_some_and(|p| p.protected);
        let mut save = false;
        let mut to_file = false;
        ui.horizontal(|ui| {
            save = ui.add_enabled(!name.is_empty() && !is_factory && !target_protected, egui::Button::new(RichText::new("Save Preset").strong()).fill(SEL_BOT)).clicked();
            to_file = ui.button("Save to file…").clicked();
        });
        if save {
            if existing.is_some() {
                self.confirm_overwrite = true;
            } else {
                self.save_current(&name);
            }
        }
        if to_file {
            let mut pp = cur.clone();
            pp.name = if name.is_empty() { cur.name.clone() } else { name.clone() };
            if let Some(f) = rfd::FileDialog::new().add_filter("Preset", &["json"]).set_file_name(format!("{}.json", pp.name)).save_file() {
                match params::save_json(&f, &pp) {
                    Ok(_) => self.message = Some((format!("Saved to {}", f.display()), false)),
                    Err(e) => self.message = Some((format!("Could not save: {e}"), true)),
                }
            }
        }
        if is_factory {
            ui.label(RichText::new("Factory presets can't be overwritten; give it a new name.").color(AMBER));
        }
        if target_protected {
            ui.label(RichText::new("That preset is protected; give it a new name.").color(AMBER));
        }
        if self.confirm_overwrite {
            let mut yes = false;
            let mut no = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("\"{name}\" already exists. Are you sure you want to overwrite it?")).color(AMBER));
                yes = ui.button("Overwrite").clicked();
                no = ui.button("Cancel").clicked();
            });
            if yes {
                self.confirm_overwrite = false;
                self.save_current(&name);
            }
            if no {
                self.confirm_overwrite = false;
            }
        }
        note(ui, &format!("User presets are kept in {}", params::presets_dir().display()));
    }

    fn c_protection(&mut self, ui: &mut egui::Ui) {
        let path = self.path;
        let (p, loaded, _) = slot_mut(self.cfg_mut(), path);
        let base = loaded.protected;
        tog(ui, "Protect this preset", &mut p.protected, base);
        note(ui, "A protected preset can be listened to and loaded, but its settings can't be changed and it can't be saved over. Save it (Save Preset) to keep the protection with the preset file; turn protection off here to edit again.");
    }

    fn c_about_preset(&mut self, ui: &mut egui::Ui) {
        let p = self.path_params().clone();
        ui.label(RichText::new(&p.name).size(16.0).strong());
        ui.label(RichText::new(format!("Author: {}", if p.author.is_empty() { "—" } else { &p.author })).color(TEXT_DIM));
        ui.label(if p.description.is_empty() { "No description." } else { p.description.as_str() });
        ui.add_space(6.0);
        note(ui, "The Adjustment Level (top right) chooses how much you see. Basic: a few controls that each move many settings. Intermediate: every processing section. Expert: adds sidechain EQs, ratio overrides, sidechain delays and dry-voice limiter targets.");
    }
}

// ---------- processing menus ----------

impl ProcessorApp {
    fn c_processing(&mut self, ui: &mut egui::Ui, menu: Menu) {
        let b = self.baseline();
        let page = self.page;
        let path = self.path;
        let pv = path_view(&self.st[self.sel].view, path).clone();
        let sel = self.sel;
        let (p, _, _) = slot_mut(&mut self.settings.stations[sel], path);
        let fm = path == PathSel::Fm;
        use Menu::*;
        match menu {
            // ----- Basic level
            BInput => {
                ctl(ui, "Noise Reduction Amount", &mut p.nr_amount_db, b.nr_amount_db, 0.0..=20.0, " dB", 1, false);
                ctl(ui, "Noise Reduction Threshold", &mut p.nr_threshold_db, b.nr_threshold_db, -80.0..=-30.0, " dB", 1, false);
                tog(ui, "Noise Reduction", &mut p.nr_enable, b.nr_enable);
                tog(ui, "Phase Scrambler", &mut p.phase_scrambler, b.phase_scrambler);
                tog(ui, "Phase Rotator", &mut p.phase_rotator, b.phase_rotator);
            }
            BEnhance => {
                group(ui, "Spectral Balance");
                ctl(ui, "Deep Bass", &mut p.deep_bass, b.deep_bass, -6.0..=6.0, "", 1, false);
                ctl(ui, "Warmth", &mut p.warmth, b.warmth, -6.0..=6.0, "", 1, false);
                ctl(ui, "Presence", &mut p.presence, b.presence, -6.0..=6.0, "", 1, false);
                ctl(ui, "Brilliance", &mut p.brilliance, b.brilliance, -6.0..=6.0, "", 1, false);
                group(ui, "Solar Plexus");
                tog(ui, "Solar Plexus", &mut p.sp_enable, b.sp_enable);
                ctl(ui, "Punch", &mut p.sp_punch, b.sp_punch, -10.0..=10.0, " dB", 1, false);
                ctl(ui, "Depth", &mut p.sp_depth, b.sp_depth, -10.0..=10.0, " dB", 1, false);
                ctl(ui, "Muscle", &mut p.sp_muscle, b.sp_muscle, -10.0..=10.0, " dB", 1, false);
                group(ui, "Bass-EFX");
                tog(ui, "Bass-EFX", &mut p.bass_efx, b.bass_efx);
                ctl(ui, "Level", &mut p.bass_efx_level, b.bass_efx_level, 0.0..=10.0, "", 1, false);
                group(ui, "Stereo Enhancer");
                tog(ui, "Stereo Enhancer", &mut p.st_enable, b.st_enable);
                ctl(ui, "Stereo Amount", &mut p.st_amount, b.st_amount, 0.0..=100.0, " %", 0, false);
            }
            BGainRiding => {
                ctl(ui, "Range", &mut p.input_agc.range_db, b.input_agc.range_db, 0.0..=24.0, " dB", 1, false);
                let mut power = p.input_agc.ratio;
                ctl(ui, "Power", &mut power, b.input_agc.ratio, 1.0..=20.0, ":1", 1, true);
                if power != p.input_agc.ratio {
                    p.input_agc.ratio = power;
                    p.wb1.ratio = (power * 0.7).max(1.0);
                }
                let speed_of = |a: &AgcParams| (10.0 - (a.release_ms / 1000.0).log2().clamp(-1.0, 4.5) * 2.0).clamp(1.0, 10.0);
                let mut speed = speed_of(&p.input_agc);
                ctl(ui, "Speed", &mut speed, speed_of(&b.input_agc), 1.0..=10.0, "", 1, false);
                if (speed - speed_of(&p.input_agc)).abs() > 1e-3 {
                    let rel = 1000.0 * 2f32.powf((10.0 - speed) / 2.0);
                    p.input_agc.release_ms = rel;
                    p.input_agc.attack_ms = rel * 0.5;
                    p.wb1.release_ms = rel * 0.2;
                    p.wb1.attack_ms = rel * 0.05;
                }
                ui.label(format!("Input AGC {:+.1} dB · WB AGC 1 {:+.1} dB", pv.input_agc_db, pv.wb1_db));
            }
            BMultiband => {
                ctl(ui, "Range", &mut p.mb_agc_range_db, b.mb_agc_range_db, 0.0..=18.0, " dB", 1, false);
                ctl(ui, "Power", &mut p.mb_agc_ratio, b.mb_agc_ratio, 1.0..=20.0, ":1", 1, true);
                tog(ui, "Multiband Compressors", &mut p.mb_comp_enable, b.mb_comp_enable);
                ctl(ui, "Compression Drive", &mut p.mb_comp_drive_db, b.mb_comp_drive_db, 0.0..=12.0, " dB", 1, false);
                ctl(ui, "Compression Threshold", &mut p.mb_comp_threshold_db, b.mb_comp_threshold_db, -12.0..=6.0, " dB", 1, false);
            }
            BFinal => {
                if p.wb2_mode == Wb2Mode::BassOnly {
                    ctl(ui, "Bass Compressor Threshold", &mut p.wb2.target_db, b.wb2.target_db, -36.0..=-4.0, " dBFS", 1, false);
                }
                ctl(ui, "Bass Clipper Threshold", &mut p.bass_clip_db, b.bass_clip_db, -12.0..=0.0, " dB", 1, false);
                if fm {
                    ctl(ui, "Final Clip Drive", &mut p.final_clip_drive_db, b.final_clip_drive_db, -6.0..=6.0, " dB", 2, false);
                    combo(ui, "preemph", "Pre-emphasis", &mut p.pre_emphasis, b.pre_emphasis, &[PreEmphasis::Us75, PreEmphasis::Us50, PreEmphasis::Off].map(|x| (x, x.label())));
                } else {
                    ctl(ui, "Treble", &mut p.hd_treble_db, b.hd_treble_db, -12.0..=0.0, " dB", 1, false);
                    ctl(ui, "Final Limiter Drive", &mut p.final_lim_drive_db, b.final_lim_drive_db, -6.0..=12.0, " dB", 1, false);
                }
            }
            // ----- Intermediate / Expert level
            Phase => {
                tog(ui, "Phase Scrambler", &mut p.phase_scrambler, b.phase_scrambler);
                tog(ui, "Phase Rotation", &mut p.phase_rotator, b.phase_rotator);
                ctl(ui, "Phase Rotation Level", &mut p.phase_rot_level, b.phase_rot_level, 1.0..=4.0, "", 0, false);
                tog(ui, "Bass-EFX", &mut p.bass_efx, b.bass_efx);
                ctl(ui, "Bass-EFX Level", &mut p.bass_efx_level, b.bass_efx_level, 0.0..=10.0, "", 1, false);
            }
            Expanders => {
                if page == 0 {
                    tog(ui, "Downward Expanders", &mut p.nr_enable, b.nr_enable);
                    ctl(ui, "Range", &mut p.nr_amount_db, b.nr_amount_db, 0.0..=20.0, " dB", 1, false);
                    ctl(ui, "Threshold", &mut p.nr_threshold_db, b.nr_threshold_db, -80.0..=-30.0, " dBFS", 1, false);
                    ctl(ui, "Target (coupled)", &mut p.exp_target_cpl, b.exp_target_cpl, -12.0..=12.0, " dB", 1, false);
                    band_grid(ui, "exp_lev", p, &b, &pv, &[("Threshold (dB)", |x| &mut x.exp_threshold_db, -12.0..=12.0, 1)]);
                } else {
                    ctl(ui, "Speed (coupled)", &mut p.exp_speed_cpl, b.exp_speed_cpl, -10.0..=10.0, "", 1, false);
                    band_grid(ui, "exp_spd", p, &b, &pv, &[("Attack (ms)", |x| &mut x.exp_attack_ms, 1.0..=500.0, 0), ("Release (ms)", |x| &mut x.exp_release_ms, 20.0..=3000.0, 0)]);
                }
                ui.label(format!("Most expansion now: {:.1} dB", pv.nr_db));
            }
            InputAgc | Wb1 | Wb2 | Wb3 => {
                let leveler = matches!(menu, InputAgc | Wb1);
                if menu == Wb2 && page == 0 {
                    combo(ui, "wb2mode", "Position", &mut p.wb2_mode, b.wb2_mode, &Wb2Mode::ALL.map(|m| (m, m.label())));
                }
                let (a, ab) = match menu {
                    InputAgc => (&mut p.input_agc, &b.input_agc),
                    Wb1 => (&mut p.wb1, &b.wb1),
                    Wb2 => (&mut p.wb2, &b.wb2),
                    _ => (&mut p.wb3, &b.wb3),
                };
                if page == 0 {
                    agc_ctls(ui, a, ab, leveler);
                } else {
                    sc_peq_ctls(ui, &format!("scpeq_{}", menu.label()), a, ab);
                }
                let now = match menu {
                    InputAgc => pv.input_agc_db,
                    Wb1 => pv.wb1_db,
                    Wb2 => pv.wb2_db,
                    _ => pv.wb3_db,
                };
                ui.label(format!("Gain now: {now:+.1} dB · {}", match pv.gate as i32 { 2 => "frozen", 1 => "gated", _ => "active" }));
            }
            SolarPlexus => {
                tog(ui, "Solar Plexus", &mut p.sp_enable, b.sp_enable);
                ctl(ui, "Input Cut-off", &mut p.sp_cutoff_hz, b.sp_cutoff_hz, 40.0..=300.0, " Hz", 0, true);
                tog(ui, "Auto Sense", &mut p.sp_autosense, b.sp_autosense);
                ctl(ui, "Punch", &mut p.sp_punch, b.sp_punch, -10.0..=10.0, " dB", 1, false);
                ctl(ui, "Depth", &mut p.sp_depth, b.sp_depth, -10.0..=10.0, " dB", 1, false);
                ctl(ui, "Muscle", &mut p.sp_muscle, b.sp_muscle, -10.0..=10.0, " dB", 1, false);
                ctl(ui, "High Pass", &mut p.sp_hpf_hz, b.sp_hpf_hz, 10.0..=100.0, " Hz", 0, true);
                note(ui, "Adds sub-harmonic bass to bass-shy material. Auto Sense backs off when the material already has enough. 0 dB is a reference point, not \"off\".");
            }
            Peq => {
                if page == 1 {
                    eq_curve(ui, p);
                } else {
                    tog(ui, "Parametric EQ", &mut p.eq_enable, b.eq_enable);
                    for (i, e) in p.eq.iter_mut().enumerate() {
                        let be = b.eq[i];
                        group(ui, &format!("Band {}", i + 1));
                        tog(ui, &format!("PEQ {}", i + 1), &mut e.enabled, be.enabled);
                        let items = EqType::ALL.map(|k| (k, k.label()));
                        combo(ui, &format!("eqt{i}"), "Mode", &mut e.kind, be.kind, &items);
                        ctl(ui, "Frequency", &mut e.freq, be.freq, 20.0..=16000.0, " Hz", 0, true);
                        ctl(ui, "Gain", &mut e.gain_db, be.gain_db, -12.0..=12.0, " dB", 1, false);
                        oct_ctl(ui, &mut e.q, be.q);
                    }
                }
            }
            StereoEnh => {
                if page == 0 {
                    tog(ui, "Stereo Enhancer", &mut p.st_enable, b.st_enable);
                    ctl(ui, "Stereo Amount", &mut p.st_amount, b.st_amount, 0.0..=100.0, " %", 0, false);
                    ctl(ui, "Target Width (coupled)", &mut p.st_width_cpl, b.st_width_cpl, -50.0..=50.0, " %", 0, false);
                    ctl(ui, "Max Gain (coupled)", &mut p.st_maxgain_cpl, b.st_maxgain_cpl, -6.0..=6.0, " dB", 1, false);
                    ctl(ui, "Max G/R (coupled)", &mut p.st_maxgr_cpl, b.st_maxgr_cpl, -6.0..=6.0, " dB", 1, false);
                    ctl(ui, "Speed (coupled)", &mut p.st_speed_cpl, b.st_speed_cpl, -10.0..=10.0, "", 1, false);
                    if self.settings.stations[sel].level == Level::Expert {
                        let (p, _, _) = slot_mut(&mut self.settings.stations[sel], path);
                        ctl(ui, "Speed", &mut p.st_speed, b.st_speed, 1.0..=10.0, "", 1, false);
                    }
                    ui.label(format!("L-R gain now: {:+.1} dB (average of the bands)", pv.stereo_db));
                } else {
                    let names = ["Below 300 Hz", "300 Hz - 3 kHz", "Above 3 kHz"];
                    type SGet = fn(&mut params::StBand) -> &mut f32;
                    let rows: [(&str, &str, SGet, std::ops::RangeInclusive<f32>, bool); 5] = [
                        ("Target Width", " %", |x| &mut x.target_width, 0.0..=200.0, false),
                        ("Max Gain", " dB", |x| &mut x.max_gain_db, 0.0..=ST_MAX_GAIN_DB, false),
                        ("Max G/R", " dB", |x| &mut x.max_gr_db, 0.0..=ST_MAX_GAIN_DB, false),
                        ("Attack", " ms", |x| &mut x.attack_ms, 10.0..=10000.0, true),
                        ("Release", " ms", |x| &mut x.release_ms, 10.0..=10000.0, true),
                    ];
                    for (k, n) in names.iter().enumerate() {
                        group(ui, n);
                        for (name, unit, get, range, log) in rows.iter() {
                            let mut bb = b.st_bands[k];
                            let base_v = *get(&mut bb);
                            let dec = if unit.contains("dB") { 1 } else { 0 };
                            ctl(ui, name, get(&mut p.st_bands[k]), base_v, range.clone(), unit, dec, *log);
                        }
                    }
                }
            }
            MbSetup => {
                let mut nb = p.mb_bands as f32;
                ctl(ui, "Bands", &mut nb, b.mb_bands as f32, 2.0..=7.0, "", 0, false);
                p.mb_bands = (nb.round() as usize).clamp(2, MAX_BANDS);
                ui.label(RichText::new(format!("Crossovers: {}", params::crossovers(p.mb_bands).iter().map(|f| format!("{f:.0} Hz")).collect::<Vec<_>>().join(" · "))).color(TEXT_DIM));
                ctl(ui, "Gating Threshold", &mut p.mb_gate_db, b.mb_gate_db, GATE_MIN_DBFS..=0.0, " dBFS", 1, false);
                ctl(ui, "Gate Delay", &mut p.mb_gate_delay_ms, b.mb_gate_delay_ms, 0.0..=2000.0, " ms", 0, false);
                ctl(ui, "Freeze Threshold", &mut p.mb_freeze_db, b.mb_freeze_db, GATE_MIN_DBFS..=-30.0, " dBFS", 1, false);
                tog(ui, "Multiband Limiters", &mut p.mb_limiters, b.mb_limiters);
            }
            MbAgc => match page {
                0 => {
                    ctl(ui, "Maximum Gain (Range)", &mut p.mb_agc_range_db, b.mb_agc_range_db, 0.0..=18.0, " dB", 1, false);
                    ctl(ui, "Ratio", &mut p.mb_agc_ratio, b.mb_agc_ratio, 1.0..=20.0, ":1", 1, true);
                    ctl(ui, "Progressive Release", &mut p.mb_progressive, b.mb_progressive, 0.0..=10.0, "", 1, false);
                    band_grid(ui, "mbagc_live", p, &b, &pv, &[]);
                }
                1 => {
                    ctl(ui, "AGC Target (coupled)", &mut p.mb_target_cpl, b.mb_target_cpl, -12.0..=12.0, " dB", 1, false);
                    ctl(ui, "Band Mix (coupled)", &mut p.mb_mix_cpl, b.mb_mix_cpl, -12.0..=12.0, " dB", 1, false);
                    ctl(ui, "Drive (coupled)", &mut p.mb_drive_cpl, b.mb_drive_cpl, -12.0..=12.0, " dB", 1, false);
                    band_grid(ui, "mbagc_lev", p, &b, &pv, &[
                        ("AGC Target (dB)", |x| &mut x.agc_target_db, -12.0..=12.0, 1),
                        ("Band Mix (dB)", |x| &mut x.mix_db, -12.0..=12.0, 1),
                        ("Drive (dB)", |x| &mut x.drive_db, -12.0..=12.0, 1),
                    ]);
                }
                2 => {
                    ctl(ui, "Speed (coupled)", &mut p.mb_speed_cpl, b.mb_speed_cpl, -10.0..=10.0, "", 1, false);
                    ctl(ui, "Peak Sense", &mut p.mb_peaksense, b.mb_peaksense, 0.0..=10.0, "", 1, false);
                    band_grid(ui, "mbagc_spd", p, &b, &pv, &[("Attack (ms)", |x| &mut x.agc_attack_ms, 50.0..=20000.0, 0), ("Release (ms)", |x| &mut x.agc_release_ms, 50.0..=30000.0, 0)]);
                }
                _ => {
                    note(ui, "Ratio Override: a different ratio once a band is above its target (0 = use the main ratio).");
                    band_grid(ui, "mbagc_ro", p, &b, &pv, &[("Ratio Override", |x| &mut x.agc_ratio_override, 0.0..=20.0, 1)]);
                }
            },
            MbComp => match page {
                0 => {
                    tog(ui, "Multiband Compressors", &mut p.mb_comp_enable, b.mb_comp_enable);
                    ctl(ui, "Drive", &mut p.mb_comp_drive_db, b.mb_comp_drive_db, 0.0..=12.0, " dB", 1, false);
                    ctl(ui, "Maximum Gain (coupled)", &mut p.mb_comp_range_cpl, b.mb_comp_range_cpl, -12.0..=12.0, " dB", 1, false);
                    ctl(ui, "Ratio (coupled)", &mut p.mb_comp_ratio_cpl, b.mb_comp_ratio_cpl, -5.0..=10.0, "", 1, false);
                    band_grid(ui, "mbc_main", p, &b, &pv, &[("Max G/R (dB)", |x| &mut x.comp_range_db, 0.0..=MB_COMP_RANGE_MAX_DB, 1), ("Ratio", |x| &mut x.comp_ratio, 1.0..=20.0, 1)]);
                }
                1 => {
                    ctl(ui, "Speed (coupled)", &mut p.mb_comp_speed_cpl, b.mb_comp_speed_cpl, -10.0..=10.0, "", 1, false);
                    ctl(ui, "Progressive (coupled)", &mut p.mb_comp_prog_cpl, b.mb_comp_prog_cpl, -10.0..=10.0, "", 1, false);
                    band_grid(ui, "mbc_spd", p, &b, &pv, &[
                        ("Attack (ms)", |x| &mut x.comp_attack_ms, 0.5..=500.0, 1),
                        ("Release (ms)", |x| &mut x.comp_release_ms, 10.0..=3000.0, 0),
                        ("Progressive", |x| &mut x.comp_progressive, 0.0..=10.0, 1),
                    ]);
                }
                _ => {
                    ctl(ui, "Sidechain Delay (coupled)", &mut p.mb_comp_scdelay_cpl, b.mb_comp_scdelay_cpl, -10.0..=20.0, " ms", 1, false);
                    band_grid(ui, "mbc_dly", p, &b, &pv, &[("Sidechain Delay (ms)", |x| &mut x.comp_sc_delay_ms, 0.0..=MB_COMP_SC_DELAY_MAX_MS, 1)]);
                }
            },
            MbThresholds => {
                ctl(ui, "Comp Target (coupled)", &mut p.mb_comp_threshold_db, b.mb_comp_threshold_db, -12.0..=6.0, " dB", 1, false);
                ctl(ui, "Lim Thresh (coupled)", &mut p.mb_lim_cpl, b.mb_lim_cpl, -12.0..=6.0, " dB", 1, false);
                band_grid(ui, "mbthr", p, &b, &pv, &[("AGC Target (dB)", |x| &mut x.agc_target_db, -12.0..=12.0, 1), ("Limiter Thresh (dB)", |x| &mut x.lim_threshold_db, -12.0..=6.0, 1)]);
            }
            DryVoice => {
                match page {
                    0 => {
                        tog(ui, "Dry Voice Detection", &mut p.dv_enable, b.dv_enable);
                        ctl(ui, "Detection Sensitivity", &mut p.dv_sensitivity, b.dv_sensitivity, 1.0..=10.0, "", 1, false);
                        note(ui, "When bare voice is detected the multiband switches to its speech settings: own AGC speeds and targets and softer limiters. The multiband lamp turns green.");
                    }
                    1 => {
                        ctl(ui, "Speed (coupled)", &mut p.dv_speed_cpl, b.dv_speed_cpl, -10.0..=10.0, "", 1, false);
                        band_grid(ui, "dv_spd", p, &b, &pv, &[("Speech Attack (ms)", |x| &mut x.dv_attack_ms, 50.0..=10000.0, 0), ("Speech Release (ms)", |x| &mut x.dv_release_ms, 50.0..=10000.0, 0)]);
                    }
                    2 => {
                        ctl(ui, "AGC Target (coupled)", &mut p.dv_target_cpl, b.dv_target_cpl, -12.0..=12.0, " dB", 1, false);
                        band_grid(ui, "dv_tgt", p, &b, &pv, &[("Speech Target (dB)", |x| &mut x.dv_agc_target_db, -12.0..=12.0, 1)]);
                    }
                    _ => {
                        ctl(ui, "Lim Target (coupled)", &mut p.dv_lim_cpl, b.dv_lim_cpl, -6.0..=9.0, " dB", 1, false);
                        band_grid(ui, "dv_lim", p, &b, &pv, &[("Limiter offset (dB)", |x| &mut x.dv_lim_offset_db, 0.0..=9.0, 1)]);
                    }
                }
                ui.label(format!("Dry voice detected: {}", if pv.dry_voice > 0.5 { "yes" } else { "no" }));
            }
            BandMix => {
                ctl(ui, "Band Mix (coupled)", &mut p.mb_mix_cpl, b.mb_mix_cpl, -12.0..=12.0, " dB", 1, false);
                band_grid(ui, "mix", p, &b, &pv, &[("Band Mix (dB)", |x| &mut x.mix_db, -12.0..=12.0, 1)]);
            }
            Final => match page {
                0 => {
                    tog(ui, "Bass Clipper", &mut p.bass_clip_enable, b.bass_clip_enable);
                    combo(ui, "bslope", "Bass Clipper Slope", &mut p.bass_clip_slope, b.bass_clip_slope, &[BassSlope::One, BassSlope::Two, BassSlope::OnePlusTwo].map(|x| (x, x.label())));
                    ctl(ui, "Bass Clipper Threshold", &mut p.bass_clip_db, b.bass_clip_db, -12.0..=0.0, " dBFS", 1, false);
                    if p.wb2_mode == Wb2Mode::BassOnly {
                        ctl(ui, "Bass Compressor Threshold", &mut p.wb2.target_db, b.wb2.target_db, -36.0..=-4.0, " dBFS", 1, false);
                    }
                    ui.label(format!("Bass clipping now: {:.1} dB", pv.bass_clip_db));
                }
                1 => {
                    ctl(ui, "Final Limiter Drive", &mut p.final_lim_drive_db, b.final_lim_drive_db, -6.0..=12.0, " dB", 1, false);
                    if fm {
                        ctl(ui, "Final Clip Drive", &mut p.final_clip_drive_db, b.final_clip_drive_db, -6.0..=6.0, " dB", 2, false);
                        combo(ui, "preemph", "Pre-emphasis", &mut p.pre_emphasis, b.pre_emphasis, &[PreEmphasis::Us75, PreEmphasis::Us50, PreEmphasis::Off].map(|x| (x, x.label())));
                        combo(ui, "lpf", "Low-pass", &mut p.lowpass_hz, b.lowpass_hz, &[(15_000.0, "15 kHz"), (16_000.0, "16 kHz"), (17_000.0, "17 kHz"), (20_000.0, "Off")]);
                    } else {
                        ctl(ui, "Treble", &mut p.hd_treble_db, b.hd_treble_db, -12.0..=0.0, " dB", 1, false);
                        combo(ui, "lpf", "Low-pass", &mut p.lowpass_hz, b.lowpass_hz, &[(15_000.0, "15 kHz"), (16_000.0, "16 kHz"), (17_000.0, "17 kHz"), (20_000.0, "Off")]);
                    }
                    ctl(ui, "Diversity Delay", &mut p.diversity_delay_ms, b.diversity_delay_ms, 0.0..=10_000.0, " ms", 0, false);
                    ui.label(format!("Limiter {:.1} dB · clipper {:.1} dB", pv.final_lim_db, pv.clip_db));
                }
                _ => {
                    tog(ui, "Loudness Limiter", &mut p.ld_lim_enable, b.ld_lim_enable);
                    ctl(ui, "Threshold", &mut p.ld_lim_threshold_lufs, b.ld_lim_threshold_lufs, -30.0..=-6.0, " LUFS", 1, false);
                    ctl(ui, "Integration Time", &mut p.ld_lim_integration_s, b.ld_lim_integration_s, 1.0..=60.0, " s", 0, false);
                    ui.label(format!("Loudness limiting now: {:.1} dB", pv.ld_lim_db));
                    note(ui, "The loudness limiter (BS.1770) turns the output down slowly whenever its measured loudness passes the threshold.");
                }
            },
            Bypass => {
                tog(ui, "Bypass Processing", &mut p.bypass, b.bypass);
                ctl(ui, "Bypass Gain", &mut p.bypass_gain_db, b.bypass_gain_db, -24.0..=12.0, " dB", 1, false);
                note(ui, "Bypass sends this path's input (after Undo) straight to its output.");
            }
            _ => {}
        }
    }
}

// ---------- meters ----------

impl ProcessorApp {
    fn station_meters(&mut self, ui: &mut egui::Ui, r: Rect) {
        let rt = &self.st[self.sel];
        let v = rt.view.clone();
        let pv: PathView = path_view(&v, self.path).clone();
        let c = self.cfg().clone();
        let silent = rt.shared.input_silent.load(Ordering::Relaxed) && Source::from_key(&c.source) == Source::Device;
        let p = ui.painter().clone();
        panel_box(&p, r);
        let modified = self.modified();
        let title = format!("{} - {}{}", c.name, self.path_params().name, if modified { " (M)" } else { "" });
        p.text(r.min + Vec2::new(8.0, 4.0), Align2::LEFT_TOP, title, FontId::proportional(11.0), if modified { MODIFIED } else { TEXT_DIM });
        let inner = Rect::from_min_max(r.min + Vec2::new(6.0, 20.0), r.max - Vec2::new(6.0, 6.0));
        let left_w = inner.width() * 0.44;
        let left = Rect::from_min_size(inner.min, Vec2::new(left_w, inner.height()));
        let label_w = 56.0;
        let bar_x0 = left.min.x + label_w;
        let bar_w = left.width() - label_w - 4.0;
        let row_h = left.height() / 3.0;
        let (in_lo, in_hi) = (-42.0, 6.0);
        let xin = |db: f32| bar_x0 + ((db - in_lo) / (in_hi - in_lo)).clamp(0.0, 1.0) * bar_w;
        let y0 = left.min.y;
        for db in [-42, -36, -30, -24, -18, -12, -6, 0, 6] {
            p.text(Pos2::new(xin(db as f32), y0), Align2::CENTER_TOP, format!("{db}"), FontId::proportional(9.5), TEXT_DIM);
        }
        let bar_area = Rect::from_min_size(Pos2::new(bar_x0, y0 + 13.0), Vec2::new(bar_w, row_h - 18.0));
        p.rect_filled(bar_area, 0, METER_BG);
        let bh = (bar_area.height() - 3.0) / 2.0;
        for (k, db) in [v.in_l, v.in_r].iter().enumerate() {
            let br = Rect::from_min_size(Pos2::new(bar_area.min.x, bar_area.min.y + 1.0 + k as f32 * (bh + 1.0)), Vec2::new(bar_w, bh));
            hramp(&p, br, (db - in_lo) / (in_hi - in_lo));
        }
        if silent {
            p.text(bar_area.center(), Align2::CENTER_CENTER, "NO SIGNAL — see Audio I/O", FontId::proportional(11.0), RED);
        }
        p.text(Pos2::new(left.min.x + label_w - 8.0, bar_area.center().y), Align2::RIGHT_CENTER, "Input", FontId::proportional(11.0), Color32::WHITE);

        // stereo enhancer: centred shape following the enhancer's L-R gain
        let st = Rect::from_min_size(Pos2::new(bar_x0, y0 + row_h + 4.0), Vec2::new(bar_w, row_h - 10.0));
        p.rect_filled(st, 0, METER_BG);
        let width = (crate::dsp::db_to_lin(pv.stereo_db) / 2.5).clamp(0.05, 1.0) * st.width() * 0.48;
        let cpt = st.center();
        for k in 0..3 {
            let hh = st.height() / 3.0;
            let wk = width * (1.0 - 0.2 * (k as f32 - 1.0).abs());
            p.rect_filled(Rect::from_min_max(Pos2::new(cpt.x - wk, st.min.y + k as f32 * hh + 1.0), Pos2::new(cpt.x + wk, st.min.y + (k + 1) as f32 * hh - 1.0)), 0, YELLOW);
        }
        p.text(Pos2::new(left.min.x + label_w - 8.0, st.center().y), Align2::RIGHT_CENTER, "St Enh", FontId::proportional(11.0), Color32::WHITE);

        // AGC: Input AGC yellow, WB AGC 1 orange extension, expanders dark red; gate/freeze lamp
        let ay = y0 + 2.0 * row_h;
        let (a_lo, a_hi) = (-12.0, 18.0);
        let ar = Rect::from_min_size(Pos2::new(bar_x0, ay + 4.0), Vec2::new(bar_w - 14.0, row_h - 18.0));
        p.rect_filled(ar, 0, METER_BG);
        let xa = |db: f32| ar.min.x + ((db - a_lo) / (a_hi - a_lo)).clamp(0.0, 1.0) * ar.width();
        let seg = |p: &egui::Painter, a: f32, b: f32, c: Color32| {
            let (x1, x2) = if a <= b { (xa(a), xa(b)) } else { (xa(b), xa(a)) };
            p.rect_filled(Rect::from_min_max(Pos2::new(x1, ar.min.y + 1.0), Pos2::new(x2.max(x1 + 1.0), ar.max.y - 1.0)), 0, c);
        };
        seg(&p, 0.0, pv.input_agc_db, YELLOW);
        seg(&p, pv.input_agc_db, pv.input_agc_db + pv.wb1_db, ORANGE);
        if pv.nr_db > 0.2 {
            seg(&p, -pv.nr_db, 0.0, DARK_RED);
        }
        let lamp = Rect::from_min_size(Pos2::new(ar.max.x + 4.0, ar.min.y), Vec2::new(10.0, ar.height()));
        let lc = match pv.gate as i32 {
            2 => RED,
            1 => Color32::from_rgb(110, 30, 30),
            _ => Color32::from_rgb(30, 34, 44),
        };
        p.rect_filled(lamp, 1, lc);
        for db in [-12, -6, 0, 6, 12, 18] {
            p.text(Pos2::new(xa(db as f32), ar.max.y + 1.0), Align2::CENTER_TOP, format!("{db:+}"), FontId::proportional(9.5), TEXT_DIM);
        }
        p.text(Pos2::new(left.min.x + label_w - 8.0, ar.center().y), Align2::RIGHT_CENTER, "AGC", FontId::proportional(11.0), Color32::WHITE);

        // multiband: AGC gain (yellow) from 0, compressor (orange) and limiter (red) below it
        let right = Rect::from_min_max(Pos2::new(left.max.x + 12.0, inner.min.y), inner.max);
        let label_h = 14.0;
        let lamp_h = 6.0;
        let mh = right.height() - label_h - lamp_h - 2.0;
        let (lo, hi) = (-24.0, 12.0);
        let fy = |db: f32| ((db - lo) / (hi - lo)).clamp(0.0, 1.0);
        for db in [12, 6, 0, -6, -12, -18, -24] {
            let yy = right.min.y + mh * (1.0 - fy(db as f32));
            p.text(Pos2::new(right.min.x + 18.0, yy), Align2::RIGHT_CENTER, format!("{db:+}"), FontId::proportional(9.0), TEXT_DIM);
        }
        let nb = pv.bands;
        let n_meters = nb + 6;
        let bw = ((right.width() - 30.0 - 40.0) / n_meters as f32 - 2.0).clamp(8.0, 22.0);
        let mut x = right.min.x + 24.0;
        let mb_start = x;
        for k in 0..nb {
            let rr = Rect::from_min_size(Pos2::new(x, right.min.y), Vec2::new(bw, mh));
            p.rect_filled(rr, 0, METER_BG);
            let a = pv.band_agc_db[k];
            vseg_range(&p, rr, fy(0.0), fy(a), YELLOW);
            let c0 = a.min(0.0);
            vseg_range(&p, rr, fy(c0), fy(c0 - pv.band_comp_db[k]), ORANGE);
            let l0 = c0 - pv.band_comp_db[k];
            vseg_range(&p, rr, fy(l0), fy(l0 - pv.band_lim_db[k]), RED);
            let e0 = l0 - pv.band_lim_db[k];
            vseg_range(&p, rr, fy(e0), fy(e0 - pv.band_exp_db[k]), DARK_RED);
            let zy = rr.max.y - mh * fy(0.0);
            p.line_segment([Pos2::new(rr.min.x, zy), Pos2::new(rr.max.x, zy)], Stroke::new(1.0, Color32::from_rgb(90, 100, 120)));
            x += bw + 2.0;
        }
        let gate_c = match pv.mb_gate as i32 {
            3 => GREEN,
            2 => RED,
            1 => Color32::from_rgb(110, 30, 30),
            _ => Color32::from_rgb(30, 34, 44),
        };
        p.rect_filled(Rect::from_min_max(Pos2::new(mb_start, right.min.y + mh + 1.0), Pos2::new(x - 2.0, right.min.y + mh + 1.0 + lamp_h)), 0, gate_c);
        p.text(Pos2::new((mb_start + x) / 2.0, right.max.y), Align2::CENTER_BOTTOM, "Multiband", FontId::proportional(10.0), TEXT_DIM);
        x += 8.0;
        let single = |p: &egui::Painter, x: &mut f32, label: &str, draw: &dyn Fn(&egui::Painter, Rect)| {
            let rr = Rect::from_min_size(Pos2::new(*x, right.min.y), Vec2::new(bw, mh));
            p.rect_filled(rr, 0, METER_BG);
            draw(p, rr);
            p.text(Pos2::new(rr.center().x, right.max.y), Align2::CENTER_BOTTOM, label, FontId::proportional(10.0), TEXT_DIM);
            *x += bw + 8.0;
        };
        let w2 = pv.wb2_db;
        single(&p, &mut x, "W2", &|p, rr| vseg_range(p, rr, fy(0.0), fy(w2), ORANGE));
        let lim = pv.final_lim_db;
        let clip = pv.clip_db;
        let fm_label = self.path.short();
        single(&p, &mut x, fm_label, &|p, rr| {
            vseg_range(p, rr, fy(0.0), fy(-lim), YELLOW);
            vseg_range(p, rr, fy(-lim), fy(-lim - clip), DARK_RED);
        });
        let mpx = v.mpx_pct;
        single(&p, &mut x, "MPX", &|p, rr| vseg_range(p, rr, 0.0, mpx / 120.0, Color32::from_rgb(80, 170, 230)));
        let start = x;
        for db in [pv.out_l, pv.out_r] {
            let rr = Rect::from_min_size(Pos2::new(x, right.min.y), Vec2::new(bw, mh));
            p.rect_filled(rr, 0, METER_BG);
            vseg_range(&p, rr, 0.0, (db + 36.0) / 36.0, YELLOW);
            x += bw + 2.0;
        }
        p.text(Pos2::new((start + x) / 2.0, right.max.y), Align2::CENTER_BOTTOM, "Out", FontId::proportional(10.0), TEXT_DIM);
    }

    fn loudness_meters(&mut self, ui: &mut egui::Ui, r: Rect) {
        let rt = &self.st[self.sel];
        let v = rt.view.clone();
        let pv = path_view(&v, self.path);
        let p = ui.painter().clone();
        panel_box(&p, r);
        p.text(r.min + Vec2::new(8.0, 4.0), Align2::LEFT_TOP, "Loudness Meters (BS.1770, LUFS: momentary / 3 s)", FontId::proportional(11.0), TEXT_DIM);
        let inner = Rect::from_min_max(r.min + Vec2::new(6.0, 20.0), r.max - Vec2::new(6.0, 6.0));
        let label_w = 70.0;
        let bar_x0 = inner.min.x + label_w;
        let bar_w = inner.width() - label_w - 6.0;
        let (lo, hi) = (-48.0, 0.0);
        let xs = |v: f32| bar_x0 + ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * bar_w;
        let row_h = inner.height() / 2.0;
        let out_name = format!("{} Out", self.path.short());
        let out_hold = if self.path != PathSel::Fm { pv.lufs_m } else { rt.out_hold };
        let rows = [("Input".to_string(), v.in_lufs_m, v.in_lufs_s, rt.in_hold), (out_name, pv.lufs_m, pv.lufs_s, out_hold)];
        for (k, (name, m, s, hold)) in rows.iter().enumerate() {
            let y0 = inner.min.y + k as f32 * row_h;
            for db in (-48..=0).step_by(6) {
                p.text(Pos2::new(xs(db as f32), y0), Align2::CENTER_TOP, format!("{db}"), FontId::proportional(9.5), TEXT_DIM);
            }
            let area = Rect::from_min_size(Pos2::new(bar_x0, y0 + 13.0), Vec2::new(bar_w, row_h - 18.0));
            p.rect_filled(area, 0, METER_BG);
            let bh = (area.height() - 3.0) / 2.0;
            for (j, val) in [*m, *s].iter().enumerate() {
                let br = Rect::from_min_size(Pos2::new(area.min.x, area.min.y + 1.0 + j as f32 * (bh + 1.0)), Vec2::new(bar_w, bh));
                hramp(&p, br, (val - lo) / (hi - lo));
            }
            let hx = xs(*hold);
            p.line_segment([Pos2::new(hx, area.min.y), Pos2::new(hx, area.max.y)], Stroke::new(2.0, YELLOW));
            p.text(Pos2::new(bar_x0 - 8.0, area.center().y), Align2::RIGHT_CENTER, name.as_str(), FontId::proportional(11.0), Color32::WHITE);
        }
    }

}
