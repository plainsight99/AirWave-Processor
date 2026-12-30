# Mechanics sheet

Sources, in order of trust:
1. **Program** – the original program, unpacked (it is UPX-packed with the markers erased;
   restoring `UPX!` and the section names in a scratch copy lets `upx -d` unpack it).
   Addresses are in the unpacked image (base 0x140000000).
2. **Manual** – the publisher's user manual (v3.31.10) and its help pages, read for parity:
   signal path, menus, controls, meters, Undo, Auto Balance, RDS, multiband frequencies.
3. **Estimated** – looked for in both, not found; our own engineering choice.

This app is original code written from this sheet; nothing was copied from the program.

## From the program (decompiled)

The deep decompiler (Ghidra) refuses the unpacked image, so functions were located through the
program's run-time type names (class name -> vtable -> constructor) and its exception table
(.pdata gives every function's start and end), then read with the built-in decompiler and the
disassembler. Each item below names the function it comes from.

| What | Real value / rule | Function |
|---|---|---|
| MPX sample rate | 192 000 Hz | float 0x141c61750, stereo/RDS oscillator 0x140007af0 |
| Pilot | 19 000 Hz; phase step 0.0989583 per MPX sample | 0x140004c60, float 0x141c61758 |
| L-R and RDS carriers | sin/cos of 2x the pilot phase; RDS = sin(3x pilot phase + RDS phase setting) | 0x140007af0 |
| RDS bit clock | 16 pilot cycles per bit; samples per bit = rate / pilot x 16 + 0.5 | 0x140007af0 |
| RDS symbol | differential bit (prev XOR new), symbol = 2*bit - 1, shaped as one sine cycle per bit: sin(2 pi k / N) | 0x140007af0 |
| Pre-emphasis curve | tau = setting x 10^-6 s; gain(f) = sqrt(1 + (2 pi f tau)^2); defaults 50 and 75 | CPreEmphasisGenerator ctor 0x14172ad10, gain 0x14172b0d0 |
| Soft clipper | x <= 16000: unchanged; above: y = 47148 - 19531 x 48828 / (x + 14648) (mirror for negatives) - a hyperbola into a 47148 ceiling | CSoftClipper ctor 0x1416fc740, process 0x1416fc7c0 |
| Band mix | sum of band x gain, gain in 1/256 steps (product >> 8) | CMultibandMixer 0x1416fc650 |
| Attack/release follower | y += (x - y) x c, one coefficient falling, one rising (int: c = 2^-shift, default shift 2; float: default 0.25); 2-pole variant runs the step twice | CAttackRelease 0x14172aa80 / 0x14172ab60, CAttackReleaseFloat 0x14172aac0 / 0x14172ab90 |
| AGC defaults | ratio exponent 0x800/0x1000 = 0.5 -> 2:1; gain limits 0x80000..0x400000 = 1/8..1 -> 18 dB; internal rate 44100 x 256 | CNewAgc ctor 0x1416fc8b0, setup 0x1416fc980 |
| Auto Balance | every 500-sample block at 48000 Hz: if max(L,R) > -40 LUFS, a channel > 18 dB below the other counts up (reset below 12 dB); timeout 3/10/30/60 x rate; balance only while both >= -50 LUFS, engage factor +0.01 / -0.005 per block in 0..1; correction = (L-R) x factor clamped to range (default 6.0), half each way via 10^(0.05 x) | CAutoBalance ctor 0x14172169c, control 0x141721bc0 |
| Downward expander (noise reduction) | level ← level + (abs(x) − level)/16; every 4 samples a peak hold (capped at the threshold, decays by 1/512) drives an envelope with 32/1024 attack and release steps; gain = envelope / threshold (1:2 expansion below threshold), never below 0x400/0x1000 = 1/4, i.e. at most 12.04 dB; gain smoothed twice by 1/16 | CNoisegate ctor 0x1416fb0a0, process 0x1416fb190 |
| Bass clipper | residue r = clamp(x, ±threshold) − x, low-passed through a cascade of one-pole stages y += (r − y)·c (c in 1/4096 steps, rounded), and added back to the delay-matched signal; the slope setting selects the cascade routine | CBassClipper 0x1416fd3d0, cascades 0x1416fd6c0 / 0x1416fdba0, recombine 0x141416a50 |
| MPX power (BS.412) | composite = 0.455 x audio sum and difference + pilot, squared and averaged over the block; dBr = 20 log10(sqrt(mean square)) + 14.9342 | CMpxPowerCalc 0x141704fe0, dBr 0x141705440, block update 0x1417054d0, constants 0x141ce2a0c / 0x141ce2a18 |
| Stereo generator controls | each control stores an integer with a scale (field 0xb0 = steps per unit), min (0x3f8), max (0x3fc) and default (0x0c). Pilot level: scale 10, 0..200 → 0..20.0 %, default 10 x 9.0 = 9.0 % (float 0x141c52ea8). De-mod clip threshold 100..150 %, default 150. Allow quadrature: scale 0.2, default 20 %, max 50 %. Mono bass: Off or 60/80/100/120/140 Hz, default 100 Hz. Stereo Sense (Auto Pilot) -20..+100, default 0; Auto Pilot default off, Maximize Mono Headroom default on; RF bandwidth controller and phase correction default off (used: the build now starts with the RF bandwidth controller off) | control setup sub_1413631e0 |
| Power limit controls | MPX Power Limit: scale 10, -30..90 → -3.0..+9.0 dBr; Power Limiter Drive (mpx_power_offset) 0..100, default 50; Limiter Style Standard / Aggressive; status meter in centibels -30..120 | control setup sub_141364480 |
| RDS controls | RDS level: scale 10, 0..150 → 0..15.0 % of deviation, default 40 = 4.0 %; RDS level in mono: -1..150, default -1 (follows the stereo level); PTY code, RBDS mode and dynamic PTY follow as choice controls | control setup sub_14136bdf0 (rds_level at 0x14136c2cb, rds_level_mono at 0x14136c399) |
| MPX clipper controls | registers "MPX Highs" (clipper_highs) and "MPX Lows" (clipper_lows) with a shared default of 100; the MPX object's output gain is 1.04 (1.0916 when the station's flag at +0x2de is set) | control setup sub_141362570 |
| Processing control ranges | each control is a 0x6f8-byte object; min at +0x3f8, max at +0x3fc, default at +0x0c, scale at +0xb0. Expander band threshold (ng_threshold) down to -90 dBFS; AGC gating and freeze thresholds down to -90 dBFS; multiband gate threshold -90..0 dBFS; stereo enhancer per-band max gain and max gain reduction 0..18 dB, target width -100..+100 %; multiband compressor max gain up to 25 dB, sidechain delay up to 40 ms; PEQ width is a bandwidth in octaves (peq_q, scale 10 = 0.1 oct steps), PEQ frequency in 50-step units; attack/release of expanders, band AGCs, compressors and stereo enhancer are 0..100 speed indexes (input AGC -10..100), not milliseconds | control setup code 0x1416d9000-0x1416e0000 (inagc_release at 0x1416da21a, min/max 0x1416da25f; stereo enhancer 0x1416dc713-0x1416dc860) |
| Phase scrambler | FFT-based, 512-point frames (log2 9), 44100 Hz | CPhaseScrambler ctor 0x14171b7a0 |
| Final limiting in pre-emphasized domain | `limited_preemp` | string table |
| Parametric EQ bands | 6 | strings "EQ 1-3", "EQ 4-6" |

Correction: the 75 µs constant first credited to 0x1401156c4 belongs to a buffer-timing routine,
not to the pre-emphasis; the pre-emphasis comes from CPreEmphasisGenerator above.

Used in the build: the soft-clip hyperbola (just before the FM hard clipper; we read the
program's units as 16-bit samples, an estimate), 1/256 band-mix steps, the AGC 2:1 / 18 dB
defaults, the whole Auto Balance rule set, the RDS sine-per-bit symbol, the pre-emphasis curve,
the stereo-generator constants, the expander's 12.04 dB floor and gain = level / threshold rule,
the bass clipper's clip-the-residue-and-low-pass-it rule (slope 1 = one stage, 2 = two stages,
1+2 = their average; the 150 Hz stage corner is estimated) and the MPX power formula with
0.455 and 14.9342, and the stereo generator's and power limiter's control ranges and defaults
(pilot 0–20 % default 9, de-mod clip 100–150 % default 150, mono bass Off/60–140 Hz default
100 Hz, Stereo Sense −20…+100, power limit −3…+9 dBr). RDS level 0–15 % default 4 %. Processing controls now use the program's ranges: gates and
freezes to -90 dBFS, stereo enhancer gains 0–18 dB, multiband compressor range to 25 dB and
sidechain delay to 40 ms, and EQ width shown as bandwidth in octaves (Q = sqrt(2^N)/(2^N-1)).
Not reproduced: the 0–100 speed indexes (our attack/release stay in ms; their mapping to time
isn't traced).
Stereo Sense moves the Auto Pilot
threshold 0.2 dB per step: that scale is estimated. Not reproduced exactly: the FFT phase
scrambler (an all-pass blend stands in) and the fixed-point AGC internals.

## From the manual

- Signal path: phase processing → downward expanders → Input AGC → Wideband AGC 1 → Solar Plexus →
  parametric EQ → stereo enhancer → multiband AGCs/limiters → multiband compression → dry voice
  detector → Wideband AGC 2 → Wideband AGC 3 → band mix → bass clipper → FM clipper / HD limiter.
- Multiband: 2–7 bands. Crossovers used = geometric middle between the published band edges:
  2: 180 · 3: 141, 1628 · 4: 42, 250, 4382 · 5: 42, 211, 993, 4886 · 6: 42, 157, 551, 1929, 7152 ·
  7: 42, 131, 378, 1098, 3183, 9777 Hz.
- Gate threshold slows AGC release by a factor of 3; freeze threshold stops gain changes.
- Spectral balance: Deep Bass → band 1 target & mix, Warmth → band 2, Presence → band 5,
  Brilliance → highest band (4+ bands); 2–3 bands: EQ only.
- Basic menus: Input Conditioning (NR amount/threshold, phase scrambler, rotator), Enhance (spectral
  balance, Solar Plexus punch/depth/muscle, Bass-EFX, stereo amount), Gain Riding (range, power,
  speed), Multiband (range, power, compressors, drive, threshold), Final (bass compressor threshold
  in Bass-Only mode, bass clipper threshold, final clip drive, pre-emphasis; HD: treble, limiter drive).
- Intermediate / Expert levels and their extras (sidechain EQ, ratio override, sidechain delay,
  dry-voice settings, expander and enhancer speeds).
- Presets: current/backup with Recall Backup A/B, Diff, Description, Load from file, Save, Save to
  file, Delete, overwrite warning, modified marks (M) and yellow controls with an arrow at the
  previous value; factory white, user yellow; double-click loads.
- Undo: Power, Bypass, declipper (level 5 = normal), 5-band expander with 5×5 band weighting,
  expansion start / transition width, peak detector attack/release, relative threshold, band-to-WB
  distance limit, maximum gain, expander attack/release, ratios 1:1 to 4:1.
- Auto Balance: range, integration 3/10/30/60 s on BS.1770 loudness; channel loss timeout
  Off/3/10/30/60 s (rules decoded above).
- Meters: BS.1770 input/output loudness, Input AGC (yellow) + WB AGC 1 (orange), gate/freeze lamp,
  multiband AGC (yellow), compressor (orange), limiter (red), gate/freeze/dry-voice lamp (green).

## Estimated

- Band target levels from a music spectrum model (flat 60–250 Hz, −6 dB/oct below, −3.6 dB/oct
  above); multiband make-up 13 dB; band limiter ceiling = full scale − make-up − 1 dB − the band's
  pre-emphasis boost; compressor threshold 9 dB above the band target.
- AGC detector 200 ms RMS; control rate 1/8 of the sample rate; default attack/release times in
  factory presets (the program sets them as power-of-two shifts from its callers, not found).
- Phase scrambler stand-in: 3 first-order all-passes (1.5/4/9 kHz) on the >800 Hz part, blended
  by crest factor (the program's is FFT-based). Phase rotator: 4 all-passes at 200 Hz. Bass-EFX: <120 Hz smear with 4 and 12 ms taps.
- Solar Plexus: octave-down flip-flop (depth), transient boost (punch), rectified harmonics (muscle),
  backing off when bass is already > 35 % of the level.
- Stereo enhancer: 3 bands (300 Hz / 3 kHz splits), lowest untouched, target S/M = 0.7 × amount.
- Dry voice: mid-band share, low bass, little L-R; limiters back off by the offset, compressors soften.
- Undo declipper: flat runs within 1.5 % of the running peak, rebuilt as a parabola up to 35 % × level.
- Look-ahead limiter 2 ms; FM ceiling −0.5 dBFS (pre-emphasized), HD −1 dBFS; pilot 9 %; RDS 4 %.
- Factory preset names and settings are our own.

## Menus and controls (from the program's own labels)

The menu layout and the control set follow the original's screens and
the label strings in the unpacked program, e.g. `mbagc_target_cpl`, `mbspeed_coupler`,
`mbpeaksense_coupler`, `mbcomp_progressive[%i]`, `mbcomp_sidechain_delay[%i]`,
`stereo_enhancer_target_width[%i]` / `max_gain` / `max_attenuation` / `attack` / `release`,
`ng_threshold[%i]` / `ng_atk` / `ng_rel` (downward expanders per band), `mbagc_alt_*` (dry-voice
speech targets and speeds), `%sgating_threshold`, `%sfreeze_threshold`, `%ssidechain_delay`,
`%speq_freq/q/level` (stage sidechain PEQ), `bass_clipper_slope` (1 / 2 / 1+2),
`loudness_limiter_thresh` / `_integr`, `diversity_delay_`, `bypass_gain`, `spx_cutoff`,
`solar_plexus_autosense`, `solar_plexus_hpf`, `phase_rotation_level`, `pilot_level`,
`clip_demodulated_peaks`, `mpx_output_delay`, `spectral_limiter_enable` (RF bandwidth
controller), `mono_bass_freq`, `auto_pilot`, `auto_pilot_sensitivity`,
`auto_pilot_max_mono_headroom`, `final_lim_drive_proxy` (MPX power limit), MPX Clipper `MPX Lows` /
`MPX Highs`, and the stage order `Core Stage1 PostWB2-PreAGC … Stage2 MbAgc+MbComp … MbLim …
SoftClip … FinalLim … LdLim`. "Coupled" controls shift every band at once.

Estimated (how each acts, not found in code): speed couplers scale times by 2^(-value/5); peak
sense blends RMS and crest-corrected peak detection; progressive release divides the release
time by 1 + progressive/10 × distance/3 dB; stereo enhancer splits at 300 Hz and 3 kHz; MPX
clipper splits at 2.2 kHz; RF bandwidth controller is a 56 kHz low-pass; BS.412 reference is
a 19 kHz-deviation sine; Auto Pilot calls mono below -30 dB L-R (shifted by Stereo Sense).
