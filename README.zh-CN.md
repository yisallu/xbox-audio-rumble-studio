# Xbox Audio Rumble Studio

[English README](README.md)

一个极简轻巧的原生 Rust Windows 桌面工具（单文件仅约 **1.3 MB**，零运行环境依赖，双击秒开），可以把电脑正在播放的系统声音实时转换成 Xbox 手柄震动反馈。

它直接监听 Windows WASAPI 系统回环音频，实时分析立体声频段与纯瞬态起伏，再通过 XInput 驱动兼容 Xbox 手柄的左右马达（左侧重型低频马达负责鼓点低音，右侧轻型马达负责人声与高频细节）。适合音乐、ASMR、视频、播客、游戏，以及任何电脑上正在播放的声音。

## 界面与效果演示

### 极简深色工作室主界面
![Xbox Audio Rumble Studio 主界面演示](assets/studio_main_ui.png)

### 双击全透明屏幕穿透悬浮模式（动态演示）
双击中间声波球即可隐藏所有背景与 UI 边框，仅保留三环脉动光效置顶穿透悬浮在桌面任意窗口、视频或浅色网页之上（空白处鼠标 100% 穿透、可自由拖动并记忆位置，再次双击或按 `Esc` 丝滑恢复主界面）：

![全透明屏幕穿透悬浮动态演示](assets/transparent_hud_live.gif)

## 功能亮点（v2.0.0 Rust 原生重写版）

- **极致轻量单文件（~1.3 MB）**：纯 Rust + Windows 原生 Direct2D / DirectWrite / WASAPI / XInput 重写，无需 Python 或浏览器内核，双击瞬间启动、体积较旧版缩小 25 倍、内存与 CPU 占用极低
- **极简深色工作室原生矢量 UI**：GPU 离屏静态层缓存 + 矢量抗锯齿渲染，支持高分屏清晰缩放，配备对称双苹果拨杆（`动效` ｜ `震动`）、实时硬件胶囊、五档模式卡、三路推子以及同风格深色「高级调音与运行日志」窗口
- **ProMotion 自适应高刷三联律动舞台**：锁定 Windows `DwmFlush()` 硬件垂直同步，连续无级放射音柱、重力抛飞小帽、双层发光声波线与无极顺滑旋转扇叶，自动适配任意屏幕刷新率（60Hz / 120Hz / 144Hz+，满载律动仅约 `1.1%` CPU，静音或关闭动效自动 `0 FPS` 休眠，拖动窗口照样满帧丝滑）
- **双击全透明屏幕穿透悬浮模式**：双击中间声波球隐藏所有背景与边框，三环光效逐像素真透明置顶悬浮在任意画面之上，环外鼠标 100% 穿透、支持自由拖动记忆坐标、双击或按 `Esc` 瞬间恢复主界面
- **手柄 `LB + RB` 组合键随时开关震动**：独立 60Hz 手柄轮询，任何时候同时按下 **LB + RB** 即可一键开启/关闭震动（后台最小化同样毫秒级响应并带轻巧确认震动）
- **事件驱动蓝牙耳机热切换 + 低音量自适应增益 + 毫秒级急刹**：直接监听 Windows CoreAudio 默认端点变更事件，切换蓝牙耳机/音箱瞬间无缝重连；低音量听歌依然有层次，暂停音乐 `< 55ms` 立即停转不拖尾
- **真立体声方位感 + 纯瞬态零底震引擎**：左右声道独立 Hann 加窗 FFT 与自适应持续基线抵消，左耳声音震左手、右耳声音震右手；仅响应鼓点、拨弦、吐字、ASMR 触发等瞬态起伏，持续长音与铺底伴奏 `~100ms` 内自动归零停转
- **会话级智能自动 + 五大模式独立记忆**：`2048` 点（`23.4 Hz` 高精度）长窗口识别器稳态锁定「音乐」「人声播客」「轻柔微颤」「游戏影院」，采用卡片顶部微光细条静默指示；五种模式各自独立保存你微调的参数，支持单模式一键「恢复默认」
- **环境底噪校准与自动记忆**：一键采样 3 秒环境底噪设定最佳门限，所有设置自动保存到同目录 `XboxAudioRumbleStudio.settings.json`，运行日志自动写入 `XboxAudioRumbleStudio.log`

## 系统要求

- Windows 10 / 11 (x64)
- Xbox 兼容 XInput 手柄
- Windows 中有可用的音频播放设备

## 下载编译版（推荐）

直接下载独立单文件 `.exe`（仅约 1.3 MB，无需安装任何运行库，下载后双击即可运行）：

- [直接下载 XboxAudioRumbleStudio.exe（最新版）](https://github.com/yisallu/xbox-audio-rumble-studio/releases/latest/download/XboxAudioRumbleStudio.exe)

## 从源码编译

需安装 [Rust 工具链](https://rustup.rs/)（Windows MSVC）：

```powershell
git clone https://github.com/yisallu/xbox-audio-rumble-studio.git
cd xbox-audio-rumble-studio
cargo build --release
```

编译产物位于 `target\release\XboxAudioRumbleStudio.exe`。

## 使用说明

1. 连接 Xbox 兼容手柄（支持 1~4 号槽位切换）。
2. 在 Windows 中播放音乐、视频、ASMR 或其他声音。
3. 双击运行 `XboxAudioRumbleStudio.exe`，默认开启「智能自动」与震动输出。
4. 根据喜好拖动「震动强度」「节奏冲击」「细节微颤」滑块，或点击卡片切换预设场景。
5. 随时**同时按下手柄 LB + RB 键**（或点击右上角开关 / 按空格键）即可开启或关闭震动。
6. **双击中间声波球**即可切换为全透明穿透悬浮模式；再次双击或按 `Esc` 恢复主界面。

## 注意事项

- 本项目基于 Windows WASAPI、XInput 与 Direct2D 原生接口开发，仅支持 Windows 系统。
- 如果未检测到手柄，请重新连接手柄或检查是否有其他手柄映射软件独占了设备。
- 暂停震动或关闭程序时会自动清零马达输出。

## 许可证

目前尚未添加许可证文件。在添加明确许可证之前，默认保留所有权利。
