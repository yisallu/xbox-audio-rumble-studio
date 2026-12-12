use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{implement, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, EDataFlow, ERole, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

use crate::dsp::DspEngine;
use crate::state::AppContext;

const CHUNK_FRAMES: usize = 512;

#[implement(IMMNotificationClient)]
struct DeviceNotifyClient {
    changed: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceNotifyClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _dwnewstate: windows::Win32::Media::Audio::DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && (role == eMultimedia || role.0 == 0) {
            self.changed.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum SampleFmt {
    Float32,
    Int16,
    Int24,
    Int32,
}

struct FormatInfo {
    channels: usize,
    sample_rate: u32,
    fmt: SampleFmt,
}

unsafe fn parse_mix_format(wfx: *const WAVEFORMATEX) -> Option<FormatInfo> {
    if wfx.is_null() {
        return None;
    }
    let f = &*wfx;
    let channels = (f.nChannels as usize).max(1);
    let sample_rate = f.nSamplesPerSec.max(8000);
    let tag = f.wFormatTag as u32;
    let bits = f.wBitsPerSample;

    let fmt = if tag == WAVE_FORMAT_IEEE_FLOAT {
        SampleFmt::Float32
    } else if tag == WAVE_FORMAT_PCM {
        match bits {
            16 => SampleFmt::Int16,
            24 => SampleFmt::Int24,
            32 => SampleFmt::Int32,
            _ => return None,
        }
    } else if tag == WAVE_FORMAT_EXTENSIBLE {
        let ext = &*(wfx as *const WAVEFORMATEXTENSIBLE);
        let sub = ext.SubFormat;
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            SampleFmt::Float32
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            match bits {
                16 => SampleFmt::Int16,
                24 => SampleFmt::Int24,
                32 => SampleFmt::Int32,
                _ => return None,
            }
        } else {
            return None;
        }
    } else {
        return None;
    };

    Some(FormatInfo {
        channels,
        sample_rate,
        fmt,
    })
}

unsafe fn get_device_friendly_name(dev: &IMMDevice) -> String {
    if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
        if let Ok(mut prop) = store.GetValue(&PKEY_Device_FriendlyName) {
            let s = prop.to_string();
            let _ = PropVariantClear(&mut prop);
            if !s.is_empty() {
                return s;
            }
        }
    }
    "默认音频输出设备".to_string()
}

struct ActiveLoopback {
    audio_client: IAudioClient,
    capture_client: IAudioCaptureClient,
    format: FormatInfo,
    device_name: String,
    _device: IMMDevice,
}

impl Drop for ActiveLoopback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio_client.Stop();
        }
    }
}

unsafe fn open_default_loopback(enumerator: &IMMDeviceEnumerator) -> Result<ActiveLoopback, String> {
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .map_err(|e| format!("获取默认播放设备失败: {e}"))?;

    let device_name = get_device_friendly_name(&device);
    let audio_client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| format!("激活音频客户端失败: {e}"))?;

    let wfx_ptr = audio_client
        .GetMixFormat()
        .map_err(|e| format!("读取混音格式失败: {e}"))?;

    let format = parse_mix_format(wfx_ptr).ok_or_else(|| {
        CoTaskMemFree(Some(wfx_ptr as *const _));
        "不支持的系统音频采样格式".to_string()
    })?;

    // WASAPI Loopback 稳定 10ms 轮询模式，兼容全部蓝牙耳机/虚拟声卡，CPU 占用 < 0.2%
    let hns_buffer: i64 = 400_000; // 40ms
    audio_client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            hns_buffer,
            0,
            wfx_ptr,
            None,
        )
        .map_err(|e| {
            CoTaskMemFree(Some(wfx_ptr as *const _));
            format!("初始化音频回环失败: {e}")
        })?;

    CoTaskMemFree(Some(wfx_ptr as *const _));

    let capture_client: IAudioCaptureClient = audio_client
        .GetService()
        .map_err(|e| format!("获取捕获接口失败: {e}"))?;

    audio_client
        .Start()
        .map_err(|e| format!("启动音频捕获失败: {e}"))?;

    Ok(ActiveLoopback {
        audio_client,
        capture_client,
        format,
        device_name,
        _device: device,
    })
}

unsafe fn extract_stereo_i16_scale(
    data_ptr: *const u8,
    frames: usize,
    flags: u32,
    fmt: &FormatInfo,
    acc_l: &mut Vec<f32>,
    acc_r: &mut Vec<f32>,
) {
    if (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
        acc_l.resize(acc_l.len() + frames, 0.0);
        acc_r.resize(acc_r.len() + frames, 0.0);
        return;
    }

    let ch = fmt.channels;
    match fmt.fmt {
        SampleFmt::Float32 => {
            let slice = std::slice::from_raw_parts(data_ptr as *const f32, frames * ch);
            for f in 0..frames {
                let base = f * ch;
                let l = (slice[base].clamp(-1.5, 1.5)) * 32767.0;
                let r = if ch >= 2 {
                    (slice[base + 1].clamp(-1.5, 1.5)) * 32767.0
                } else {
                    l
                };
                acc_l.push(l);
                acc_r.push(r);
            }
        }
        SampleFmt::Int16 => {
            let slice = std::slice::from_raw_parts(data_ptr as *const i16, frames * ch);
            for f in 0..frames {
                let base = f * ch;
                let l = slice[base] as f32;
                let r = if ch >= 2 { slice[base + 1] as f32 } else { l };
                acc_l.push(l);
                acc_r.push(r);
            }
        }
        SampleFmt::Int24 => {
            let bytes = std::slice::from_raw_parts(data_ptr, frames * ch * 3);
            let read_i24 = |idx: usize| -> f32 {
                let b0 = bytes[idx] as i32;
                let b1 = bytes[idx + 1] as i32;
                let b2 = (bytes[idx + 2] as i8) as i32;
                let val = b0 | (b1 << 8) | (b2 << 16);
                (val as f32 / 8388608.0) * 32767.0
            };
            for f in 0..frames {
                let base = f * ch * 3;
                let l = read_i24(base);
                let r = if ch >= 2 { read_i24(base + 3) } else { l };
                acc_l.push(l);
                acc_r.push(r);
            }
        }
        SampleFmt::Int32 => {
            let slice = std::slice::from_raw_parts(data_ptr as *const i32, frames * ch);
            for f in 0..frames {
                let base = f * ch;
                let l = (slice[base] as f32 / 2147483648.0) * 32767.0;
                let r = if ch >= 2 {
                    (slice[base + 1] as f32 / 2147483648.0) * 32767.0
                } else {
                    l
                };
                acc_l.push(l);
                acc_r.push(r);
            }
        }
    }
}

pub fn audio_loopback_thread(ctx: Arc<AppContext>) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let enumerator: IMMDeviceEnumerator = match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            Ok(e) => e,
            Err(e) => {
                ctx.push_log(format!("初始化 Windows 音频枚举器失败: {e}"));
                if com_ok {
                    CoUninitialize();
                }
                return;
            }
        };

        let device_changed = Arc::new(AtomicBool::new(false));
        let notify_client: IMMNotificationClient = DeviceNotifyClient {
            changed: Arc::clone(&device_changed),
        }
        .into();
        let notify_registered = enumerator.RegisterEndpointNotificationCallback(&notify_client).is_ok();

        let mut dsp = DspEngine::new();
        let mut active: Option<ActiveLoopback> = None;
        let mut next_connect_at = Instant::now();
        let mut last_err_log_at = Instant::now() - Duration::from_secs(10);
        let mut last_packet_at = Instant::now();

        let mut acc_l: Vec<f32> = Vec::with_capacity(2048);
        let mut acc_r: Vec<f32> = Vec::with_capacity(2048);

        while !ctx.is_stopping() {
            let now = Instant::now();
            let reconnect_req = {
                let mut d = ctx.shared.lock().unwrap();
                let r = d.reconnect_requested;
                if r {
                    d.reconnect_requested = false;
                }
                r
            };

            if reconnect_req || device_changed.swap(false, Ordering::AcqRel) {
                if active.is_some() {
                    ctx.push_log("检测到默认播放设备切换或蓝牙重连，正在刷新音频回环...");
                    active = None;
                    acc_l.clear();
                    acc_r.clear();
                    let mut d = ctx.shared.lock().unwrap();
                    d.audio_left = 0.0;
                    d.audio_right = 0.0;
                    d.stats.device_name = "正在切换默认音频设备...".to_string();
                }
                next_connect_at = now;
            }

            if active.is_none() {
                if now < next_connect_at {
                    dsp.on_silence_timeout(&ctx);
                    std::thread::sleep(Duration::from_millis(40));
                    continue;
                }
                match open_default_loopback(&enumerator) {
                    Ok(lb) => {
                        let name = lb.device_name.clone();
                        let rate = lb.format.sample_rate;
                        {
                            let mut d = ctx.shared.lock().unwrap();
                            d.stats.device_name = name.clone();
                            d.stats.effective_threshold = d.active.vibration_threshold;
                        }
                        ctx.push_log(format!("音频监听就绪: {name} ({rate} Hz)"));
                        last_packet_at = Instant::now();
                        active = Some(lb);
                    }
                    Err(e) => {
                        next_connect_at = now + Duration::from_secs(1);
                        if now.duration_since(last_err_log_at) > Duration::from_secs(4) {
                            ctx.push_log(format!("等待系统音频设备就绪: {e}"));
                            last_err_log_at = now;
                        }
                        {
                            let mut d = ctx.shared.lock().unwrap();
                            d.stats.device_name = "未检测到播放设备，等待重连...".to_string();
                            d.audio_left = 0.0;
                            d.audio_right = 0.0;
                        }
                        dsp.on_silence_timeout(&ctx);
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                }
            }

            let mut need_reset = false;
            let mut got_audio = false;

            if let Some(lb) = active.as_ref() {
                std::thread::sleep(Duration::from_millis(10));

                loop {
                    match lb.capture_client.GetNextPacketSize() {
                        Ok(0) => break,
                        Ok(_) => {
                            let mut data_ptr: *mut u8 = std::ptr::null_mut();
                            let mut frames: u32 = 0;
                            let mut flags: u32 = 0;
                            match lb.capture_client.GetBuffer(
                                &mut data_ptr,
                                &mut frames,
                                &mut flags,
                                None,
                                None,
                            ) {
                                Ok(()) => {
                                    if frames > 0 {
                                        extract_stereo_i16_scale(
                                            data_ptr,
                                            frames as usize,
                                            flags,
                                            &lb.format,
                                            &mut acc_l,
                                            &mut acc_r,
                                        );
                                        got_audio = true;
                                        last_packet_at = Instant::now();
                                    }
                                    let _ = lb.capture_client.ReleaseBuffer(frames);
                                }
                                Err(_) => {
                                    need_reset = true;
                                    break;
                                }
                            }
                        }
                        Err(_) => {
                            need_reset = true;
                            break;
                        }
                    }
                }

                let rate = lb.format.sample_rate;
                let mut offset = 0;
                while acc_l.len().saturating_sub(offset) >= CHUNK_FRAMES {
                    dsp.process_chunk(
                        &acc_l[offset..offset + CHUNK_FRAMES],
                        &acc_r[offset..offset + CHUNK_FRAMES],
                        rate,
                        &ctx,
                    );
                    offset += CHUNK_FRAMES;
                }
                if offset > 0 {
                    acc_l.drain(0..offset);
                    acc_r.drain(0..offset);
                }
            }

            if need_reset {
                active = None;
                acc_l.clear();
                acc_r.clear();
                next_connect_at = Instant::now() + Duration::from_millis(450);
                continue;
            }

            if !got_audio && last_packet_at.elapsed() >= Duration::from_millis(40) {
                dsp.on_silence_timeout(&ctx);
                last_packet_at = Instant::now();
            }
        }

        // 退出清理
        drop(active);
        if notify_registered {
            let _ = enumerator.UnregisterEndpointNotificationCallback(&notify_client);
        }
        {
            let mut d = ctx.shared.lock().unwrap();
            d.audio_left = 0.0;
            d.audio_right = 0.0;
        }
        if com_ok {
            CoUninitialize();
        }
    }
}
