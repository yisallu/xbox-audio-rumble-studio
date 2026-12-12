# Xbox Audio Rumble Studio

[中文说明](README.zh-CN.md)

Xbox Audio Rumble Studio is a lightweight, native Rust Windows desktop utility (~1.3 MB standalone executable, zero runtime dependencies) that turns live system audio into tactile Xbox controller vibration. It listens directly to Windows WASAPI loopback audio, analyzes stereo frequency bands and pure acoustic transients in real time, and drives an XInput-compatible controller's left/right motors with zero lag.

It is designed for music, ASMR, videos, podcasts, games, and any audio playing on your PC.

## Preview

### Minimalist Studio Main UI
![Xbox Audio Rumble Studio Main UI](assets/studio_main_ui.png)

### Double-Click Per-Pixel Transparent Floating HUD (Live Demo)
Double-click the center sphere to strip away all window chrome and backgrounds — leaving only the glowing 3-ring visualizer floating transparently over any desktop app, video, or webpage (freely draggable, click-through gaps, double-click again or press `Esc` to restore):

![Transparent Floating HUD Live Demo](assets/transparent_hud_live.gif)

## Features (v2.0.0 Native Rust Rewrite)

- **Ultra-Light Native Executable (~1.3 MB)**: Pure Rust + Windows native Direct2D / DirectWrite / WASAPI / XInput — instant cold launch, zero Python or WebView runtime overhead, and ultra-low idle memory & CPU usage
- **Minimalist Dark Studio UI**: Crisp high-DPI vector rendering with GPU-cached static UI layer, Apple-style animated switches (`动效` / `震动`), 5 scene preset cards, precision feel sliders, and a matching dark Advanced Tuning & Live Log window
- **ProMotion Adaptive VSync Visualizer**: Hardware `DwmFlush()` VBlank-synced 3-disc radial visualizer + continuous clockwise motor fans matching your monitor's refresh rate (`60Hz` / `120Hz` / `144Hz+`, `~1.1%` CPU under active animation, `0 FPS` sleep when paused or toggled off)
- **Double-Click Per-Pixel Transparent Floating HUD**: Double-click the center sphere to hide all backgrounds and borders, leaving only the glowing 3-ring visualizer floating transparently on top of any screen content (kernel-level click-through outside the discs, smooth dragging with remembered coordinates, double-click or `Esc` to restore seamlessly)
- **LB + RB Controller Shortcut**: Press **LB + RB** simultaneously on your Xbox controller at any time to toggle vibration on or off (independent 60Hz polling, works even when audio is paused or minimized, with subtle haptic confirmation)
- **Event-Driven Bluetooth & Headphone Hot-Switch**: Subscribes to Windows CoreAudio `IMMNotificationClient` endpoint events directly so switching Bluetooth headphones (Bose / AirPods / FreeBuds) or speakers reconnects instantly, with non-compressing low-volume auto-gain and `< 55ms` instant pause brake
- **True Stereo Directional & Pure Onset Haptics**: Independent Left/Right Hann-windowed FFT + adaptive baseline cancellation (`fast_env - bg_env`) — vibrates sharply on drum hits, plucks, spoken syllables, and binaural triggers with left/right spatial directionality, settling to `0.0%` stillness within `~100ms` on sustained pads or white noise
- **Session-Scale Smart Auto & 5 Independent Presets**: `2048`-point (`23.4 Hz` bin) long-window classifier calmly locks onto *Music*, *Vocal / Podcast*, *ASMR / Quiet*, or *Game / Cinema* with subtle top-bar glow indication and zero mid-session jitter; every mode independently saves your custom tweaks with one-click per-mode **Restore Default**
- **One-Tap Ambient Calibration & Persistence**: Samples 3 seconds of background noise to set an optimal trigger threshold and saves per-mode profiles automatically to `XboxAudioRumbleStudio.settings.json`

## Requirements

- Windows 10 / 11 (x64)
- An Xbox-compatible XInput controller
- Audio playing through a Windows playback device

## Download Standalone EXE (Recommended)

Download the single standalone executable directly — ~1.3 MB, no installation or runtime required:

- [Download XboxAudioRumbleStudio.exe (Latest Release)](https://github.com/yisallu/xbox-audio-rumble-studio/releases/latest/download/XboxAudioRumbleStudio.exe)

## Build from Source

Requires the [Rust toolchain](https://rustup.rs/) (MSVC target on Windows):

```powershell
git clone https://github.com/yisallu/xbox-audio-rumble-studio.git
cd xbox-audio-rumble-studio
cargo build --release
```

The compiled executable will be generated at `target\release\XboxAudioRumbleStudio.exe`.

## Usage

1. Connect an Xbox-compatible controller (slots 1–4 selectable).
2. Play music, videos, ASMR, or games on Windows.
3. Launch `XboxAudioRumbleStudio.exe`.
4. Keep **Smart Auto** active or pick a preset card (*Vocal Clarity*, *Bass Immersion*, *Soft Texture*, *Full-Band Punch*).
5. Adjust **Intensity**, **Rhythm Punch**, and **Subtle Texture** sliders to taste.
6. Press **LB + RB** together on the controller (or click the top-right switch / press `Space`) at any time to toggle vibration on or off.
7. Double-click the center sphere to enter transparent floating HUD mode; double-click again or press `Esc` to return.

Settings are automatically saved beside the executable as `XboxAudioRumbleStudio.settings.json`, and runtime logs are written to `XboxAudioRumbleStudio.log`.

## Notes

- Uses Windows XInput, WASAPI, and Direct2D APIs (Windows-only).
- If the controller is not detected, reconnect it or check whether another controller mapper is taking exclusive control.
- Vibration is automatically zeroed when toggled off or when the app exits.

## License

No license has been added yet. All rights reserved unless a license file is added later.
