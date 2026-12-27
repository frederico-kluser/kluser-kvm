//! Reconhecimento do runner. Temporário: some antes da revisão.
#![allow(
    clippy::all,
    clippy::undocumented_unsafe_blocks,
    unsafe_op_in_unsafe_fn,
    dead_code,
    unused
)]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    sonda::main();
}

#[cfg(windows)]
mod sonda {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use kkvm_lab::scene;
    use windows::Foundation::Metadata::ApiInformation;
    use windows::Foundation::TypedEventHandler;
    use windows::Graphics::Capture::*;
    use windows::Graphics::DirectX::Direct3D11::*;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct3D::Fxc::*;
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::*;
    use windows::Win32::System::Performance::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::System::Variant::*;
    use windows::Win32::System::WinRT::Direct3D11::*;
    use windows::Win32::System::WinRT::Graphics::Capture::*;
    use windows::Win32::System::WinRT::*;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{
        BOOL, GUID, HSTRING, IInspectable, Interface, PCSTR, PCWSTR, PWSTR, Result, s, w,
    };

    macro_rules! say { ($($t:tt)*) => {{ println!("SONDA {}", format!($($t)*)); }} }

    const STAGES: [(&str, fn()); 6] = [
        ("borda", border),
        ("janela", window_capture),
        ("decodificador", decoders),
        ("shader", shader),
        ("donas", owners),
        ("escolha", choose),
    ];

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if let Some((_, stage)) = STAGES.iter().find(|s| args.iter().any(|a| a == s.0)) {
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            stage();
            return;
        }
        for (name, _) in STAGES {
            println!("SONDA ===== {name}");
            let start = Instant::now();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg(name)
                .spawn()
                .unwrap();
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break format!("{status}");
                }
                if start.elapsed() > Duration::from_secs(100) {
                    let _ = child.kill();
                    break "morta por prazo".to_string();
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            println!("SONDA ===== {name}: {status} em {:?}", start.elapsed());
        }
    }

    fn text(units: &[u16]) -> String {
        let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    fn shell(command: &str) {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", command])
            .output();
        match out {
            Ok(out) => {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    if !line.trim().is_empty() {
                        say!("| {}", line.trim_end());
                    }
                }
                let err = String::from_utf8_lossy(&out.stderr).to_string();
                if !err.trim().is_empty() {
                    say!("erro: {}", err.chars().take(300).collect::<String>());
                }
            }
            Err(e) => say!("powershell: {e}"),
        }
    }

    // ---------------------------------------------------------------- sistema

    fn system() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        say!(
            "captura suportada: {:?}",
            GraphicsCaptureSession::IsSupported()
        );
        for n in [8, 10, 12, 14, 15, 16, 17, 18, 19, 20] {
            let name = HSTRING::from("Windows.Foundation.UniversalApiContract");
            let has = ApiInformation::IsApiContractPresentByMajor(&name, n);
            say!("contrato {n}: {has:?}");
        }
        for dll in [
            "mfplat.dll",
            "mf.dll",
            "mfh264enc.dll",
            "msmpeg2vdec.dll",
            "mfreadwrite.dll",
            "d3d11.dll",
            "d3dcompiler_47.dll",
            "d2d1.dll",
        ] {
            let path = format!("C:\\Windows\\System32\\{dll}");
            say!("{dll}: {:?}", std::fs::metadata(&path).map(|m| m.len()));
            let loaded = unsafe { GetModuleHandleW(&HSTRING::from(dll)) };
            say!("  já carregada no processo: {}", loaded.is_ok());
        }
        shell(
            "(Get-CimInstance Win32_OperatingSystem | Select-Object Caption,BuildNumber | Format-List | Out-String)",
        );
        shell(
            "Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,CurrentHorizontalResolution,CurrentVerticalResolution | Format-List | Out-String",
        );
        shell(
            "Get-ChildItem C:\\Windows\\SystemApps | Where-Object Name -match 'Capture|Picker' | Select-Object -ExpandProperty Name",
        );
        shell("Get-AppxPackage -Name '*Picker*' | Select-Object -ExpandProperty PackageFullName");
        shell("Get-AppxPackage -Name '*Capture*' | Select-Object -ExpandProperty PackageFullName");
        shell(
            "Get-WindowsFeature Server-Media-Foundation | Format-Table Name,InstallState | Out-String",
        );
        shell(
            "Get-CimInstance Win32_Processor | Select-Object Name,NumberOfLogicalProcessors | Format-List | Out-String",
        );
    }

    // ---------------------------------------------------------------- placas

    fn device(
        kind: D3D_DRIVER_TYPE,
        video: bool,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext, D3D_FEATURE_LEVEL)> {
        let mut device = None;
        let mut context = None;
        let mut level = D3D_FEATURE_LEVEL::default();
        let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if video {
            flags |= D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        }
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                kind,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                Some(&mut context),
            )?;
        }
        Ok((device.unwrap(), context.unwrap(), level))
    }

    fn cards() {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
            for n in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(n) else {
                    break;
                };
                let d = adapter.GetDesc1().unwrap();
                say!(
                    "placa {n}: {} fabricante {:#x} memória {} MB marcas {}",
                    text(&d.Description),
                    d.VendorId,
                    d.DedicatedVideoMemory >> 20,
                    d.Flags
                );
                for m in 0.. {
                    let Ok(output) = adapter.EnumOutputs(m) else {
                        break;
                    };
                    let o = output.GetDesc().unwrap();
                    say!(
                        "  saída {m}: {} {:?} rotação {:?}",
                        text(&o.DeviceName),
                        o.DesktopCoordinates,
                        o.Rotation
                    );
                    if let Ok(six) = output.cast::<IDXGIOutput6>() {
                        let o = six.GetDesc1().unwrap();
                        say!("  cores {:?} bits {}", o.ColorSpace, o.BitsPerColor);
                    }
                }
            }
            for (name, kind) in [
                ("da placa", D3D_DRIVER_TYPE_HARDWARE),
                ("WARP", D3D_DRIVER_TYPE_WARP),
            ] {
                for video in [false, true] {
                    match device(kind, video) {
                        Err(e) => say!("D3D11 {name}, vídeo {video}: {e}"),
                        Ok((device, context, level)) => {
                            say!("D3D11 {name}, vídeo {video}: nível {:#x}", level.0);
                            if let Err(e) = processor(&device, &context) {
                                say!("  processador de vídeo: {e}");
                            }
                        }
                    }
                }
            }
        }
    }

    unsafe fn texture(
        device: &ID3D11Device,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
        bind: u32,
        cpu: u32,
        data: Option<(&[u8], u32)>,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: cpu,
            MiscFlags: 0,
        };
        let initial = data.map(|(bytes, pitch)| D3D11_SUBRESOURCE_DATA {
            pSysMem: bytes.as_ptr().cast(),
            SysMemPitch: pitch,
            SysMemSlicePitch: 0,
        });
        let mut out = None;
        device.CreateTexture2D(
            &desc,
            initial.as_ref().map(|i| i as *const _),
            Some(&mut out),
        )?;
        Ok(out.unwrap())
    }

    /// Lê uma textura da placa. Devolve as linhas e o passo delas.
    unsafe fn read_back(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
    ) -> Result<(Vec<u8>, usize, D3D11_TEXTURE2D_DESC)> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        let staging = texture(
            device,
            (desc.Width, desc.Height),
            desc.Format,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
            None,
        )?;
        context.CopyResource(&staging, source);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let rows = if desc.Format == DXGI_FORMAT_NV12 {
            desc.Height * 3 / 2
        } else {
            desc.Height
        };
        let bytes =
            std::slice::from_raw_parts(map.pData as *const u8, (map.RowPitch * rows) as usize)
                .to_vec();
        context.Unmap(&staging, 0);
        Ok((bytes, map.RowPitch as usize, desc))
    }

    unsafe fn processor(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<()> {
        let video: ID3D11VideoDevice = device.cast()?;
        say!(
            "  perfis de decodificação: {}",
            video.GetVideoDecoderProfileCount()
        );
        for n in 0..video.GetVideoDecoderProfileCount() {
            say!("    {:?}", video.GetVideoDecoderProfile(n));
        }
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            InputWidth: 2560,
            InputHeight: 1440,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            OutputWidth: 1920,
            OutputHeight: 1080,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let list = video.CreateVideoProcessorEnumerator(&desc)?;
        let mut caps = D3D11_VIDEO_PROCESSOR_CAPS::default();
        list.GetVideoProcessorCaps(&mut caps)?;
        say!("  processador de vídeo: {caps:?}");
        for (name, format) in [
            ("BGRA8", DXGI_FORMAT_B8G8R8A8_UNORM),
            ("RGBA16F", DXGI_FORMAT_R16G16B16A16_FLOAT),
            ("NV12", DXGI_FORMAT_NV12),
        ] {
            say!("  {name}: {:?}", list.CheckVideoProcessorFormat(format));
        }
        let run = video.CreateVideoProcessor(&list, 0)?;
        let size = (2560, 1440);
        let picture = scene::bgra(size, 0x1234_5678);
        let source = texture(
            device,
            size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            0,
            Some((&picture, size.0 * 4)),
        )?;
        let target = texture(
            device,
            (1920, 1080),
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
            None,
        )?;
        let mut input = None;
        video.CreateVideoProcessorInputView(
            &source,
            &list,
            &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            },
            Some(&mut input),
        )?;
        let mut output = None;
        video.CreateVideoProcessorOutputView(
            &target,
            &list,
            &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            },
            Some(&mut output),
        )?;
        let pipe: ID3D11VideoContext1 = context.cast()?;
        pipe.VideoProcessorSetStreamAutoProcessingMode(&run, 0, false);
        pipe.VideoProcessorSetStreamColorSpace1(&run, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        pipe.VideoProcessorSetOutputColorSpace1(&run, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        let start = Instant::now();
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(input.clone()),
            ..Default::default()
        };
        pipe.VideoProcessorBlt(&run, output.as_ref().unwrap(), 0, &[stream])?;
        let (bytes, stride, _) = read_back(device, context, &target)?;
        say!("  conversão e leitura: {:?}", start.elapsed());
        let seen = scene::read((1920, 1080), |x, y| nv12(&bytes, stride, 1080, x, y));
        say!("  cena depois da conversão: {seen:?}");
        for (x, y) in [(10, 10), (1910, 10), (10, 1070), (1910, 1070), (960, 600)] {
            say!("  ponto {x},{y}: {:?}", nv12(&bytes, stride, 1080, x, y));
        }
        Ok(())
    }

    /// BT.709 de 16 a 235.
    fn nv12(bytes: &[u8], stride: usize, height: usize, x: u32, y: u32) -> [u8; 3] {
        let (x, y) = (x as usize, y as usize);
        let l = f32::from(bytes[y * stride + x]) - 16.0;
        let c = stride * height + (y / 2) * stride + (x / 2) * 2;
        let (u, v) = (f32::from(bytes[c]) - 128.0, f32::from(bytes[c + 1]) - 128.0);
        let l = l * 255.0 / 219.0;
        let (u, v) = (u * 255.0 / 224.0, v * 255.0 / 224.0);
        [l + 1.5748 * v, l - 0.1873 * u - 0.4681 * v, l + 1.8556 * u]
            .map(|c| c.round().clamp(0.0, 255.0) as u8)
    }

    fn to_nv12((width, height): (u32, u32), bgra: &[u8]) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut out = vec![0; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                let p = &bgra[(y * w + x) * 4..][..3];
                let (b, g, r) = (f32::from(p[0]), f32::from(p[1]), f32::from(p[2]));
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                out[y * w + x] = (16.0 + l * 219.0 / 255.0).round() as u8;
                if x % 2 == 0 && y % 2 == 0 {
                    let u = (b - l) / 1.8556;
                    let v = (r - l) / 1.5748;
                    let c = w * h + (y / 2) * w + x;
                    out[c] = (128.0 + u * 224.0 / 255.0).round() as u8;
                    out[c + 1] = (128.0 + v * 224.0 / 255.0).round() as u8;
                }
            }
        }
        out
    }

    // ---------------------------------------------------------------- mfts

    fn transforms() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            say!("MFStartup: {:?}", MFStartup(MF_VERSION, MFSTARTUP_LITE));
            let h264 = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            for (what, category) in [
                ("codificador", MFT_CATEGORY_VIDEO_ENCODER),
                ("decodificador", MFT_CATEGORY_VIDEO_DECODER),
            ] {
                for (kind, flags) in [
                    ("da placa", MFT_ENUM_FLAG_HARDWARE),
                    ("síncrono", MFT_ENUM_FLAG_SYNCMFT),
                    ("assíncrono", MFT_ENUM_FLAG_ASYNCMFT),
                ] {
                    let mut list = std::ptr::null_mut();
                    let mut count = 0;
                    let encoder = what == "codificador";
                    let found = MFTEnumEx(
                        category,
                        flags | MFT_ENUM_FLAG_SORTANDFILTER,
                        (!encoder).then_some(&h264 as *const _),
                        encoder.then_some(&h264 as *const _),
                        &mut list,
                        &mut count,
                    );
                    say!("{what} {kind}: {found:?}, {count}");
                    for n in 0..count as usize {
                        let Some(activate) = (*list.add(n)).take() else {
                            continue;
                        };
                        let mut name = [0u16; 200];
                        let _ = activate.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut name, None);
                        say!("  {}", text(&name));
                        match activate.ActivateObject::<IMFTransform>() {
                            Err(e) => say!("    não ativa: {e}"),
                            Ok(mft) => {
                                if let Ok(a) = mft.GetAttributes() {
                                    for (name, key) in [
                                        ("D3D11", MF_SA_D3D11_AWARE),
                                        ("D3D9", MF_SA_D3D_AWARE),
                                        ("assíncrona", MF_TRANSFORM_ASYNC),
                                    ] {
                                        say!("    {name}: {:?}", a.GetUINT32(&key).ok());
                                    }
                                    say!("    atributos: {:?}", a.GetCount());
                                }
                                if let Ok(api) = mft.cast::<ICodecAPI>() {
                                    codec_api(&api);
                                }
                            }
                        }
                    }
                    CoTaskMemFree(Some(list as *const c_void));
                }
            }
        }
    }

    const KNOBS: [(&str, GUID); 22] = [
        ("AVLowLatencyMode", CODECAPI_AVLowLatencyMode),
        ("RateControlMode", CODECAPI_AVEncCommonRateControlMode),
        ("MeanBitRate", CODECAPI_AVEncCommonMeanBitRate),
        ("MaxBitRate", CODECAPI_AVEncCommonMaxBitRate),
        ("BufferSize", CODECAPI_AVEncCommonBufferSize),
        ("Quality", CODECAPI_AVEncCommonQuality),
        ("QualityVsSpeed", CODECAPI_AVEncCommonQualityVsSpeed),
        ("GOPSize", CODECAPI_AVEncMPVGOPSize),
        ("BPictureCount", CODECAPI_AVEncMPVDefaultBPictureCount),
        ("ForceKeyFrame", CODECAPI_AVEncVideoForceKeyFrame),
        ("CABAC", CODECAPI_AVEncH264CABACEnable),
        ("MaxNumRefFrame", CODECAPI_AVEncVideoMaxNumRefFrame),
        ("ContentType", CODECAPI_AVEncVideoContentType),
        ("NumWorkerThreads", CODECAPI_AVEncNumWorkerThreads),
        ("MaxQP", CODECAPI_AVEncVideoMaxQP),
        ("MinQP", CODECAPI_AVEncVideoMinQP),
        ("AdaptiveMode", CODECAPI_AVEncAdaptiveMode),
        ("SliceControlMode", CODECAPI_AVEncSliceControlMode),
        ("CommonLowLatency", CODECAPI_AVEncCommonLowLatency),
        ("RealTime", CODECAPI_AVEncCommonRealTime),
        ("DecAcceleration", CODECAPI_AVDecVideoAcceleration_H264),
        ("DecMaxWidth", CODECAPI_AVDecVideoMaxCodedWidth),
    ];

    unsafe fn codec_api(api: &ICodecAPI) {
        for (name, key) in KNOBS {
            if api.IsSupported(&key).is_ok() {
                let modifiable = api.IsModifiable(&key);
                let value = api.GetValue(&key).map(|v| format!("{v:?}"));
                let default = api.GetDefaultValue(&key).map(|v| format!("{v:?}"));
                let (mut low, mut high, mut step) =
                    (VARIANT::default(), VARIANT::default(), VARIANT::default());
                let range = api
                    .GetParameterRange(&key, &mut low, &mut high, &mut step)
                    .map(|()| format!("{low:?}..{high:?} por {step:?}"));
                say!(
                    "    {name}: muda {modifiable:?} valor {value:?} padrão {default:?} faixa {range:?}"
                );
            }
        }
    }

    // ---------------------------------------------------------------- codificador

    unsafe fn media_type(
        subtype: &GUID,
        (width, height): (u32, u32),
        fps: u32,
    ) -> Result<IMFMediaType> {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT64(
            &MF_MT_FRAME_SIZE,
            u64::from(width) << 32 | u64::from(height),
        )?;
        t.SetUINT64(&MF_MT_FRAME_RATE, u64::from(fps) << 32 | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        Ok(t)
    }

    struct Plan {
        size: (u32, u32),
        fps: u32,
        bitrate: u32,
        low: bool,
        frames: u32,
        rate: Option<u32>,
        level: bool,
    }

    /// Codifica cenas. Devolve cada quadro.
    unsafe fn encode(plan: &Plan) -> Result<Vec<Vec<u8>>> {
        let mft: IMFTransform = CoCreateInstance(&CMSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?;
        let api: ICodecAPI = mft.cast()?;
        let set = |name: &str, key: &GUID, value: VARIANT| {
            let done = api.SetValue(key, &value);
            say!("  {name}: {done:?}");
        };
        if plan.low {
            set("baixa latência", &CODECAPI_AVLowLatencyMode, true.into());
        }
        if let Some(rate) = plan.rate {
            set(
                "controle da taxa",
                &CODECAPI_AVEncCommonRateControlMode,
                rate.into(),
            );
        }
        set(
            "taxa",
            &CODECAPI_AVEncCommonMeanBitRate,
            plan.bitrate.into(),
        );
        set("GOP", &CODECAPI_AVEncMPVGOPSize, 0x7FFF_FFFFu32.into());
        set("sem B", &CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
        set("CABAC", &CODECAPI_AVEncH264CABACEnable, true.into());
        let out = media_type(&MFVideoFormat_H264, plan.size, plan.fps)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, plan.bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        if plan.level {
            out.SetUINT32(&MF_MT_MPEG2_LEVEL, eAVEncH264VLevel4_2.0 as u32)?;
        }
        mft.SetOutputType(0, &out, 0)?;
        mft.SetInputType(0, &media_type(&MFVideoFormat_NV12, plan.size, plan.fps)?, 0)?;
        let info = mft.GetOutputStreamInfo(0)?;
        let mut input = MFT_INPUT_STREAM_INFO::default();
        mft.GetInputStreamInfo(0, &mut input)?;
        say!("  entrada {input:?}; saída {info:?}");
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut times = Vec::new();
        let pictures: Vec<Vec<u8>> = (1..=plan.frames.min(8))
            .map(|n| to_nv12(plan.size, &scene::bgra(plan.size, n)))
            .collect();
        for n in 1..=plan.frames {
            if n == 7 {
                set(
                    "quadro-chave",
                    &CODECAPI_AVEncVideoForceKeyFrame,
                    1u32.into(),
                );
            }
            if n == 12 {
                set(
                    "nova taxa",
                    &CODECAPI_AVEncCommonMeanBitRate,
                    (plan.bitrate / 4).into(),
                );
            }
            let picture = &pictures[(n as usize - 1) % pictures.len()];
            let buffer = MFCreateMemoryBuffer(picture.len() as u32)?;
            let mut at = std::ptr::null_mut();
            buffer.Lock(&mut at, None, None)?;
            std::ptr::copy_nonoverlapping(picture.as_ptr(), at, picture.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(picture.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(i64::from(n) * 10_000_000 / i64::from(plan.fps))?;
            sample.SetSampleDuration(10_000_000 / i64::from(plan.fps))?;
            let start = Instant::now();
            mft.ProcessInput(0, &sample, 0)?;
            let fed = start.elapsed();
            let mut got = 0;
            loop {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 20))?)?;
                let mut data = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(Some(sample)),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0;
                let done = mft.ProcessOutput(0, &mut data, &mut status);
                let sample = ManuallyDrop::take(&mut data[0].pSample);
                drop(ManuallyDrop::take(&mut data[0].pEvents));
                match done {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) => {
                        say!("  quadro {n}: saída {e}");
                        break;
                    }
                    Ok(()) => {}
                }
                got += 1;
                let sample = sample.unwrap();
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut at, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut at, None, Some(&mut length))?;
                let bytes = std::slice::from_raw_parts(at, length as usize).to_vec();
                buffer.Unlock()?;
                let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(9);
                if n <= 14 || key != 0 {
                    say!(
                        "  quadro {n}: {} bytes, limpo {key}, entrada {fed:?}, total {:?}, NAL {:?}, instante {:?}",
                        bytes.len(),
                        start.elapsed(),
                        nals(&bytes),
                        sample.GetSampleTime()
                    );
                }
                frames.push(bytes);
            }
            times.push((start.elapsed(), got));
        }
        let mut sorted: Vec<_> = times.iter().map(|t| t.0).collect();
        sorted.sort();
        say!(
            "  {} saídas para {} entradas; mediana {:?}, p95 {:?}, máx {:?}; sem saída: {}",
            frames.len(),
            plan.frames,
            sorted[sorted.len() / 2],
            sorted[sorted.len() * 95 / 100],
            sorted[sorted.len() - 1],
            times.iter().filter(|t| t.1 == 0).count()
        );
        let late: usize = frames.iter().skip(frames.len() / 2).map(Vec::len).sum();
        say!("  bytes na segunda metade: {late}");
        Ok(frames)
    }

    fn split(bytes: &[u8]) -> Vec<&[u8]> {
        let mut starts = Vec::new();
        let mut at = 0;
        while at + 3 <= bytes.len() {
            if bytes[at..at + 3] == [0, 0, 1] {
                starts.push(at + 3);
                at += 3;
            } else {
                at += 1;
            }
        }
        let mut out = Vec::new();
        for (n, &start) in starts.iter().enumerate() {
            let end = starts.get(n + 1).map_or(bytes.len(), |next| next - 3);
            out.push(&bytes[start..end]);
        }
        out
    }

    fn nals(bytes: &[u8]) -> Vec<String> {
        split(bytes)
            .iter()
            .map(|nal| {
                let kind = nal[0] & 31;
                if matches!(kind, 6..=9) {
                    let hex: String = nal.iter().take(80).map(|b| format!("{b:02x}")).collect();
                    format!("{kind}:{hex}")
                } else {
                    format!("{kind}:{}b", nal.len())
                }
            })
            .collect()
    }

    fn encoders() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
            for (name, plan) in [
                (
                    "640x360 baixa latência, CBR",
                    Plan {
                        size: (640, 360),
                        fps: 30,
                        bitrate: 4_000_000,
                        low: true,
                        frames: 30,
                        rate: Some(0),
                        level: true,
                    },
                ),
                (
                    "640x360 sem baixa latência",
                    Plan {
                        size: (640, 360),
                        fps: 30,
                        bitrate: 4_000_000,
                        low: false,
                        frames: 40,
                        rate: None,
                        level: false,
                    },
                ),
                (
                    "1920x1080 a 60, baixa latência, LowDelayVBR",
                    Plan {
                        size: (1920, 1080),
                        fps: 60,
                        bitrate: 12_000_000,
                        low: true,
                        frames: 90,
                        rate: Some(4),
                        level: true,
                    },
                ),
                (
                    "1280x720 a 30, baixa latência, CBR",
                    Plan {
                        size: (1280, 720),
                        fps: 30,
                        bitrate: 6_000_000,
                        low: true,
                        frames: 60,
                        rate: Some(0),
                        level: true,
                    },
                ),
            ] {
                say!("== {name}");
                match encode(&plan) {
                    Err(e) => say!("  falhou: {e}"),
                    Ok(frames) => {
                        for (how, low) in [("baixa latência", true), ("comum", false)] {
                            say!("  -- decodificar, {how}");
                            if let Err(e) = decode(&frames, plan.size, low) {
                                say!("  decodificador: {e}");
                            }
                        }
                    }
                }
            }
        }
    }

    unsafe fn decode(frames: &[Vec<u8>], size: (u32, u32), low: bool) -> Result<()> {
        let mft: IMFTransform = CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
        if low {
            let api: ICodecAPI = mft.cast()?;
            say!(
                "  baixa latência: {:?}",
                api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(1u32))
            );
        }
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        mft.SetInputType(0, &input, 0)?;
        let choose = || -> Result<IMFMediaType> {
            for n in 0.. {
                let t = mft.GetOutputAvailableType(0, n)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    mft.SetOutputType(0, &t, 0)?;
                    return Ok(t);
                }
            }
            unreachable!()
        };
        let mut kind = choose()?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        let mut times = Vec::new();
        let mut late = 0;
        for (n, frame) in frames.iter().enumerate() {
            let buffer = MFCreateMemoryBuffer(frame.len() as u32)?;
            let mut at = std::ptr::null_mut();
            buffer.Lock(&mut at, None, None)?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), at, frame.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(frame.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(n as i64 * 166_667)?;
            let start = Instant::now();
            mft.ProcessInput(0, &sample, 0)?;
            let mut out = 0;
            loop {
                let info = mft.GetOutputStreamInfo(0)?;
                let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                let sample = if provides {
                    None
                } else {
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                    Some(sample)
                };
                let mut data = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(sample),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0;
                let done = mft.ProcessOutput(0, &mut data, &mut status);
                let sample = ManuallyDrop::take(&mut data[0].pSample);
                drop(ManuallyDrop::take(&mut data[0].pEvents));
                match done {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        kind = choose()?;
                        let mut area = MFVideoArea::default();
                        let raw = std::slice::from_raw_parts_mut(
                            (&mut area as *mut MFVideoArea).cast::<u8>(),
                            size_of::<MFVideoArea>(),
                        );
                        let aperture = kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None);
                        let fsize = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                        say!(
                            "  quadro {}: formato novo {}x{}, passo {:?}, recorte {aperture:?} {:?} {:?} {:?}, matriz {:?}, faixa {:?}, primárias {:?}, função {:?}, dados {:?}",
                            n + 1,
                            fsize >> 32,
                            fsize & 0xFFFF_FFFF,
                            kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32),
                            area.OffsetX.value,
                            area.OffsetY.value,
                            area.Area,
                            kind.GetUINT32(&MF_MT_YUV_MATRIX).ok(),
                            kind.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok(),
                            kind.GetUINT32(&MF_MT_VIDEO_PRIMARIES).ok(),
                            kind.GetUINT32(&MF_MT_TRANSFER_FUNCTION).ok(),
                            mft.GetOutputStreamInfo(0),
                        );
                        continue;
                    }
                    Err(e) => {
                        say!("  quadro {}: saída {e}", n + 1);
                        break;
                    }
                    Ok(()) => {}
                }
                out += 1;
                let sample = sample.unwrap();
                if n < 8 {
                    let fsize = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                    let (stride, rows) = ((fsize >> 32) as usize, (fsize & 0xFFFF_FFFF) as usize);
                    let buffer = sample.GetBufferByIndex(0)?;
                    let (mut at, mut length) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut at, None, Some(&mut length))?;
                    let bytes = std::slice::from_raw_parts(at, length as usize);
                    let seen = scene::read(size, |x, y| nv12(bytes, stride, rows, x, y));
                    say!(
                        "  quadro {}: imagem de {length} bytes, cena {seen:?}, corrompido {:?}, instante {:?}, em {:?}",
                        n + 1,
                        sample.GetUINT32(&MFSampleExtension_FrameCorruption).ok(),
                        sample.GetSampleTime(),
                        start.elapsed()
                    );
                    buffer.Unlock()?;
                }
            }
            late += usize::from(out == 0);
            times.push(start.elapsed());
        }
        times.sort();
        say!(
            "  {} quadros; mediana {:?}, p95 {:?}, máx {:?}; sem imagem na hora: {late}",
            frames.len(),
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times[times.len() - 1]
        );
        // Um quadro que falta: o que ele devolve?
        if frames.len() > 10 {
            mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
            for (n, frame) in [(1, &frames[0]), (3, &frames[2]), (4, &frames[3])] {
                let buffer = MFCreateMemoryBuffer(frame.len() as u32)?;
                let mut at = std::ptr::null_mut();
                buffer.Lock(&mut at, None, None)?;
                std::ptr::copy_nonoverlapping(frame.as_ptr(), at, frame.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(frame.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                say!(
                    "  falta o 2, entra o {n}: {:?}",
                    mft.ProcessInput(0, &sample, 0)
                );
                for _ in 0..3 {
                    let info = mft.GetOutputStreamInfo(0)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                    let mut data = [MFT_OUTPUT_DATA_BUFFER {
                        dwStreamID: 0,
                        pSample: ManuallyDrop::new(Some(sample)),
                        dwStatus: 0,
                        pEvents: ManuallyDrop::new(None),
                    }];
                    let mut status = 0;
                    let done = mft.ProcessOutput(0, &mut data, &mut status);
                    let sample = ManuallyDrop::take(&mut data[0].pSample);
                    drop(ManuallyDrop::take(&mut data[0].pEvents));
                    match done {
                        Ok(()) => say!(
                            "    sai imagem, corrompida {:?}, estado {:#x}",
                            sample
                                .unwrap()
                                .GetUINT32(&MFSampleExtension_FrameCorruption)
                                .ok(),
                            data[0].dwStatus
                        ),
                        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                            choose()?;
                        }
                        Err(e) => {
                            say!("    {e}");
                            break;
                        }
                    }
                }
            }
            // Lixo no lugar de um quadro.
            let junk = vec![0x55u8; 2000];
            let buffer = MFCreateMemoryBuffer(junk.len() as u32)?;
            let mut at = std::ptr::null_mut();
            buffer.Lock(&mut at, None, None)?;
            std::ptr::copy_nonoverlapping(junk.as_ptr(), at, junk.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(junk.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            say!("  lixo: {:?}", mft.ProcessInput(0, &sample, 0));
        }
        Ok(())
    }

    // ---------------------------------------------------------------- janelas

    unsafe extern "system" fn collect(window: HWND, out: LPARAM) -> BOOL {
        (*(out.0 as *mut Vec<HWND>)).push(window);
        true.into()
    }

    fn windows_now() -> Vec<HWND> {
        let mut out: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    fn describe(window: HWND) -> String {
        unsafe {
            let (mut title, mut class) = ([0u16; 200], [0u16; 200]);
            GetWindowTextW(window, &mut title);
            GetClassNameW(window, &mut class);
            let mut rect = RECT::default();
            let _ = GetWindowRect(window, &mut rect);
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            let mut path = [0u16; 400];
            let mut length = path.len() as u32;
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) {
                let _ = QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &mut length,
                );
                let _ = CloseHandle(handle);
            }
            let path = text(&path);
            let file = path.rsplit('\\').next().unwrap_or("").to_string();
            format!(
                "{:?} [{}] '{}' {file} visível {} {:?} dono {:?} estilo {:#x}/{:#x}",
                window.0,
                text(&class),
                text(&title),
                IsWindowVisible(window).as_bool(),
                rect,
                GetWindow(window, GW_OWNER).map(|w| w.0).ok(),
                GetWindowLongPtrW(window, GWL_STYLE),
                GetWindowLongPtrW(window, GWL_EXSTYLE),
            )
        }
    }

    fn visible() -> Vec<HWND> {
        windows_now()
            .into_iter()
            .filter(|w| unsafe { IsWindowVisible(*w).as_bool() })
            .collect()
    }

    // ---------------------------------------------------------------- captura

    static NUMBER: AtomicU32 = AtomicU32::new(1);

    unsafe extern "system" fn plain(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        DefWindowProcW(w, m, a, b)
    }

    unsafe fn window(name: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, r: RECT) -> HWND {
        let class = WNDCLASSW {
            lpfnWndProc: Some(plain),
            lpszClassName: name,
            hInstance: GetModuleHandleW(PCWSTR::null()).unwrap().into(),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            ex,
            name,
            name,
            style,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(class.hInstance),
            None,
        )
        .unwrap()
    }

    /// Uma janela que cobre a tela com a cena, trocando o número a cada quadro.
    fn painter(stop: Arc<AtomicBool>, pause: Duration, area: RECT) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || unsafe {
            let h = window(
                w!("kkvm-cena"),
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                WS_POPUP | WS_VISIBLE,
                area,
            );
            let size = (
                (area.right - area.left) as u32,
                (area.bottom - area.top) as u32,
            );
            let pictures: Vec<_> = (0..16).map(|n| scene::bgra(size, n + 1)).collect();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.0 as i32,
                    biHeight: -(size.1 as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut n = 0;
            while !stop.load(SeqCst) {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                let dc = GetDC(Some(h));
                SetDIBitsToDevice(
                    dc,
                    0,
                    0,
                    size.0,
                    size.1,
                    0,
                    0,
                    0,
                    size.1,
                    pictures[n % pictures.len()].as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(Some(h), dc);
                NUMBER.store((n % pictures.len()) as u32 + 1, SeqCst);
                n += 1;
                std::thread::sleep(pause);
            }
            let _ = DestroyWindow(h);
        })
    }

    fn primary() -> (HMONITOR, RECT) {
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info);
            (monitor, info.rcMonitor)
        }
    }

    fn capture() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        }
        for (name, kind) in [
            ("da placa", D3D_DRIVER_TYPE_HARDWARE),
            ("WARP", D3D_DRIVER_TYPE_WARP),
        ] {
            for format in [
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXPixelFormat::R16G16B16A16Float,
            ] {
                say!("== D3D11 {name}, {format:?}");
                if let Err(e) = capture_with(kind, format) {
                    say!("  falhou: {e}");
                }
            }
        }
    }

    fn capture_with(kind: D3D_DRIVER_TYPE, format: DirectXPixelFormat) -> Result<()> {
        unsafe {
            let (device, context, _) = device(kind, false)?;
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let (monitor, area) = primary();
            let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
            say!(
                "  item: '{}' {:?}",
                item.DisplayName()?.to_string_lossy(),
                item.Size()?
            );
            let before = visible();
            let dxgi: IDXGIDevice = device.cast()?;
            let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let pool =
                Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, format, 2, item.Size()?)?;
            let (send, frames) = mpsc::channel();
            let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |pool: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                    if let Some(pool) = pool.as_ref() {
                        let mut count = 0;
                        while let Ok(frame) = pool.TryGetNextFrame() {
                            count += 1;
                            let _ = send.send((Instant::now(), now_100ns(), frame));
                        }
                        if count > 1 {
                            say!("  {count} quadros em um aviso");
                        }
                    }
                    Ok(())
                },
            );
            pool.FrameArrived(&handler)?;
            item.Closed(
                &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(|_, _| {
                    say!("  item fechado");
                    Ok(())
                }),
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            say!(
                "  ponteiro {:?}, borda {:?}, intervalo {:?}",
                session.IsCursorCaptureEnabled(),
                session.IsBorderRequired(),
                session.MinUpdateInterval()
            );
            let start = Instant::now();
            session.StartCapture()?;
            match frames.recv_timeout(Duration::from_secs(5)) {
                Err(e) => say!("  nenhum quadro da tela parada: {e}"),
                Ok((at, now, frame)) => {
                    say!(
                        "  primeiro quadro em {:?}, idade {} us, tamanho {:?}",
                        at - start,
                        (now - frame.SystemRelativeTime()?.duration) / 10,
                        frame.ContentSize()?
                    );
                }
            }
            for w in visible() {
                if !before.contains(&w) {
                    say!("  janela nova com a captura: {}", describe(w));
                }
            }
            let quiet = frames.recv_timeout(Duration::from_secs(1)).is_ok();
            say!("  com a tela parada chegam outros: {quiet}");
            let stop = Arc::new(AtomicBool::new(false));
            let painter = painter(stop.clone(), Duration::from_millis(33), area);
            let start = Instant::now();
            let (mut count, mut ages, mut right, mut wrong) = (0, Vec::new(), 0, Vec::new());
            let mut costs = Vec::new();
            while start.elapsed() < Duration::from_secs(4) {
                let Ok((_, now, frame)) = frames.recv_timeout(Duration::from_millis(500)) else {
                    continue;
                };
                count += 1;
                ages.push((now - frame.SystemRelativeTime()?.duration) / 10);
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                let texture: ID3D11Texture2D = access.GetInterface()?;
                let begin = Instant::now();
                let (bytes, stride, desc) = read_back(&device, &context, &texture)?;
                costs.push(begin.elapsed());
                if count == 1 {
                    say!("  textura: {desc:?}");
                }
                if format == DirectXPixelFormat::B8G8R8A8UIntNormalized {
                    let size = (
                        (area.right - area.left) as u32,
                        (area.bottom - area.top) as u32,
                    );
                    match scene::read(size, |x, y| {
                        let at = y as usize * stride + x as usize * 4;
                        [bytes[at + 2], bytes[at + 1], bytes[at]]
                    }) {
                        Ok(_) => right += 1,
                        Err(e) => wrong.push(e),
                    }
                } else if count == 20 {
                    let at = |x: usize, y: usize| {
                        let p = y * stride + x * 8;
                        [0, 2, 4]
                            .map(|c| half(u16::from_le_bytes([bytes[p + c], bytes[p + c + 1]])))
                    };
                    let (w, h) = (
                        (area.right - area.left) as usize,
                        (area.bottom - area.top) as usize,
                    );
                    say!(
                        "  em ponto flutuante: vermelho {:?}, branco {:?}, cinza {:?}",
                        at(w / 32, h / 18),
                        at(w * 31 / 32, h * 17 / 18),
                        at(w / 32, h * 3 / 18)
                    );
                }
            }
            stop.store(true, SeqCst);
            let _ = painter.join();
            ages.sort();
            costs.sort();
            say!(
                "  {count} quadros em 4 s; cena certa em {right}; erradas {:?}; idade mediana {:?} us máx {:?} us; leitura mediana {:?}",
                wrong.iter().take(3).collect::<Vec<_>>(),
                ages.get(ages.len() / 2),
                ages.last(),
                costs.get(costs.len() / 2)
            );
            let begin = Instant::now();
            session.Close()?;
            pool.Close()?;
            say!("  fechar: {:?}", begin.elapsed());
            Ok(())
        }
    }

    fn half(bits: u16) -> f32 {
        let (sign, exponent, fraction) = (
            bits >> 15,
            i32::from(bits >> 10 & 31),
            f32::from(bits & 1023),
        );
        let value = match exponent {
            0 => fraction / 1024.0 * 2f32.powi(-14),
            _ => (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
        };
        if sign == 1 { -value } else { value }
    }

    fn now_100ns() -> i64 {
        let (mut count, mut frequency) = (0, 0);
        unsafe {
            let _ = QueryPerformanceCounter(&mut count);
            let _ = QueryPerformanceFrequency(&mut frequency);
        }
        (i128::from(count) * 10_000_000 / i128::from(frequency)) as i64
    }

    // ---------------------------------------------------------------- seletor

    const WM_CANCEL: u32 = WM_APP + 1;
    const WM_DESTROY_OWNER: u32 = WM_APP + 2;

    struct Picking {
        thread: std::thread::JoinHandle<()>,
        owner: isize,
        result: mpsc::Receiver<std::result::Result<GraphicsCaptureItem, String>>,
    }

    fn pick(shown: bool) -> Picking {
        let (send, result) = mpsc::channel();
        let (tell, owner) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED).unwrap();
            let style = if shown {
                WS_POPUP | WS_VISIBLE
            } else {
                WS_POPUP
            };
            let h = window(w!("kkvm-dona"), WS_EX_TOOLWINDOW, style, RECT::default());
            let picker = GraphicsCapturePicker::new().unwrap();
            picker
                .cast::<IInitializeWithWindow>()
                .unwrap()
                .Initialize(h)
                .unwrap();
            let start = Instant::now();
            let op = picker.PickSingleItemAsync();
            say!(
                "  PickSingleItemAsync voltou em {:?}: {}",
                start.elapsed(),
                op.is_ok()
            );
            let op = match op {
                Ok(op) => op,
                Err(e) => {
                    let _ = send.send(Err(format!("{e}")));
                    let _ = tell.send(0);
                    return;
                }
            };
            op.when(move |r| {
                let _ = send.send(r.map_err(|e| format!("{e} ({:?})", e.code())));
            })
            .unwrap();
            tell.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                match m.message {
                    WM_CANCEL => {
                        let start = Instant::now();
                        say!("  Cancel: {:?} em {:?}", op.Cancel(), start.elapsed());
                    }
                    WM_DESTROY_OWNER => {
                        let start = Instant::now();
                        say!(
                            "  DestroyWindow: {:?} em {:?}",
                            DestroyWindow(h),
                            start.elapsed()
                        );
                    }
                    _ => {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                }
            }
        });
        let owner = owner.recv().unwrap();
        Picking {
            thread,
            owner,
            result,
        }
    }

    fn news(before: &[HWND], known: &mut BTreeSet<isize>) -> Vec<HWND> {
        visible()
            .into_iter()
            .filter(|w| !before.contains(w) && known.insert(w.0 as isize))
            .collect()
    }

    fn picker() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        }
        for (name, shown, close) in [
            ("dona escondida, Cancel", false, WM_CANCEL),
            ("dona escondida, destruir a dona", false, WM_DESTROY_OWNER),
            ("dona visível de tamanho zero, Cancel", true, WM_CANCEL),
        ] {
            say!("== {name}");
            let before = visible();
            let picking = pick(shown);
            let mut known = BTreeSet::new();
            let mut opened: Vec<HWND> = Vec::new();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
                for w in news(&before, &mut known) {
                    say!("  aos {:?}: {}", start.elapsed(), describe(w));
                    opened.push(w);
                }
                if let Ok(result) = picking.result.try_recv() {
                    say!("  acabou sozinho: {result:?}");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            unsafe {
                let front = GetForegroundWindow();
                say!("  em primeiro plano: {}", describe(front));
                let _ = PostMessageW(
                    Some(HWND(picking.owner as *mut c_void)),
                    close,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            let start = Instant::now();
            say!(
                "  resultado: {:?} em {:?}",
                picking.result.recv_timeout(Duration::from_secs(5)),
                start.elapsed()
            );
            while start.elapsed() < Duration::from_secs(5) {
                opened.retain(|w| unsafe { IsWindowVisible(*w).as_bool() });
                if opened.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            say!(
                "  janelas que ficaram depois de {:?}: {}",
                start.elapsed(),
                opened.len()
            );
            for w in opened {
                say!("    {}", describe(w));
            }
        }
    }

    // ---------------------------------------------------------------- escolha

    unsafe fn tree(automation: &IUIAutomation, window: HWND) -> Result<Vec<IUIAutomationElement>> {
        let root = automation.ElementFromHandle(window)?;
        let all = root.FindAll(TreeScope_Descendants, &automation.CreateTrueCondition()?)?;
        let mut out = Vec::new();
        for n in 0..all.Length()? {
            out.push(all.GetElement(n)?);
        }
        Ok(out)
    }

    fn choose() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
            let before = visible();
            let picking = pick2(Owner::Layered);
            let mut known = BTreeSet::new();
            let mut opened: Vec<HWND> = Vec::new();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
                opened.extend(news(&before, &mut known));
                std::thread::sleep(Duration::from_millis(50));
            }
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            for step in 0..3 {
                say!("== passo {step}");
                for &w in &opened {
                    if !IsWindowVisible(w).as_bool() {
                        continue;
                    }
                    say!("  janela {}", describe(w));
                    let Ok(all) = tree(&automation, w) else {
                        say!("  sem árvore");
                        continue;
                    };
                    let mut chosen = None;
                    for e in &all {
                        let (name, class, id) = (
                            String::from_utf16_lossy(&e.CurrentName().unwrap_or_default()),
                            String::from_utf16_lossy(&e.CurrentClassName().unwrap_or_default()),
                            String::from_utf16_lossy(&e.CurrentAutomationId().unwrap_or_default()),
                        );
                        let kind = e.CurrentControlType().unwrap_or_default();
                        say!(
                            "    tipo {} '{name}' [{class}] #{id} {:?} ativo {:?}",
                            kind.0,
                            e.CurrentBoundingRectangle().unwrap_or_default(),
                            e.CurrentIsEnabled().map(|b| b.as_bool()).ok()
                        );
                        if step == 0 && kind == UIA_ListItemControlTypeId && chosen.is_none() {
                            chosen = Some(e.clone());
                        }
                        if step == 1 && kind == UIA_ButtonControlTypeId && chosen.is_none() {
                            let lower = name.to_lowercase();
                            if lower.contains("start")
                                || lower.contains("captur")
                                || lower.contains("select")
                            {
                                chosen = Some(e.clone());
                            }
                        }
                    }
                    if let Some(e) = chosen {
                        if step == 0 {
                            let p = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                UIA_SelectionItemPatternId,
                            );
                            say!("  escolher: {:?}", p.and_then(|p| p.Select()));
                        } else {
                            let p = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(
                                UIA_InvokePatternId,
                            );
                            say!("  apertar: {:?}", p.and_then(|p| p.Invoke()));
                        }
                    }
                }
                if let Ok(result) = picking.result.recv_timeout(Duration::from_secs(2)) {
                    match result {
                        Ok(item) => {
                            say!("  escolhido: '{:?}' {:?}", item.DisplayName(), item.Size());
                            let interop: IGraphicsCaptureItemInterop = windows::core::factory::<
                                GraphicsCaptureItem,
                                IGraphicsCaptureItemInterop,
                            >(
                            )
                            .unwrap();
                            let own: GraphicsCaptureItem =
                                interop.CreateForMonitor(primary().0).unwrap();
                            say!("  do monitor: '{:?}' {:?}", own.DisplayName(), own.Size());
                        }
                        Err(e) => say!("  terminou: {e}"),
                    }
                    break;
                }
            }
        }
    }

    // ---------------------------------------------------------------- borda

    fn edges() -> String {
        unsafe {
            let dc = GetDC(None);
            let (_, r) = primary();
            let (w, h) = (r.right, r.bottom);
            let points = [
                (0, 0),
                (1, 1),
                (2, 2),
                (3, 3),
                (w / 2, 0),
                (w / 2, 1),
                (w / 2, 2),
                (w / 2, h - 1),
                (0, h / 2),
                (w - 1, h / 2),
                (w - 2, h / 2),
            ];
            let all: Vec<String> = points
                .iter()
                .map(|(x, y)| {
                    let c = GetPixel(dc, *x, *y).0;
                    format!("{:02x}{:02x}{:02x}", c & 255, c >> 8 & 255, c >> 16 & 255)
                })
                .collect();
            ReleaseDC(None, dc);
            all.join(" ")
        }
    }

    type Slot = Arc<(
        Mutex<Option<(i64, Direct3D11CaptureFrame)>>,
        std::sync::Condvar,
        AtomicU64,
    )>;

    struct Grab {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        winrt: IDirect3DDevice,
        pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        item: GraphicsCaptureItem,
        slot: Slot,
        closed: Arc<AtomicBool>,
    }

    unsafe fn grab(item: GraphicsCaptureItem) -> Result<Grab> {
        let (device, context, _) = device(D3D_DRIVER_TYPE_HARDWARE, false)?;
        let _ = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            item.Size()?,
        )?;
        let slot: Slot = Arc::new((
            Mutex::new(None),
            std::sync::Condvar::new(),
            AtomicU64::new(0),
        ));
        let to = slot.clone();
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
                if let Some(pool) = pool.as_ref() {
                    while let Ok(frame) = pool.TryGetNextFrame() {
                        let at = frame.SystemRelativeTime()?.duration;
                        let old = to.0.lock().unwrap().replace((at, frame));
                        drop(old);
                        to.2.fetch_add(1, SeqCst);
                        to.1.notify_all();
                    }
                }
                Ok(())
            }),
        )?;
        let closed = Arc::new(AtomicBool::new(false));
        let tell = closed.clone();
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                tell.store(true, SeqCst);
                Ok(())
            }),
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        Ok(Grab {
            device,
            context,
            winrt,
            pool,
            session,
            item,
            slot,
            closed,
        })
    }

    fn border() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .unwrap();
            say!("  antes:   {}", edges());
            let g = grab(interop.CreateForMonitor(primary().0).unwrap()).unwrap();
            say!("  pronta:  {}", edges());
            g.session.StartCapture().unwrap();
            for n in 0..8 {
                std::thread::sleep(Duration::from_millis(150));
                say!("  durante {n}: {}", edges());
            }
            say!("  quadros: {}", g.slot.2.load(SeqCst));
            let start = Instant::now();
            g.session.Close().unwrap();
            let one = start.elapsed();
            g.pool.Close().unwrap();
            say!("  fechar: sessão {one:?}, com a fila {:?}", start.elapsed());
            for n in 0..6 {
                say!("  depois {n} aos {:?}: {}", start.elapsed(), edges());
                std::thread::sleep(Duration::from_millis(100));
            }
            say!(
                "  TryGetNextFrame depois de fechar: {:?}",
                g.pool.TryGetNextFrame().map(|_| ())
            );
            say!(
                "  StartCapture depois de fechar: {:?}",
                g.session.StartCapture()
            );
            say!("  item fechou: {}", g.closed.load(SeqCst));
        }
    }

    // ---------------------------------------------------------------- janela

    fn window_capture() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
            let size = Arc::new(Mutex::new((1920i32, 1080i32)));
            let stop = Arc::new(AtomicBool::new(false));
            let (tell, handle) = mpsc::channel();
            let painted = Arc::new(AtomicU64::new(0));
            let painter = {
                let (size, stop, painted) = (size.clone(), stop.clone(), painted.clone());
                std::thread::spawn(move || {
                    let (width, height) = *size.lock().unwrap();
                    let h = window(
                        w!("kkvm-grande"),
                        WS_EX_TOOLWINDOW,
                        WS_POPUP | WS_VISIBLE,
                        RECT {
                            left: 0,
                            top: 0,
                            right: width,
                            bottom: height,
                        },
                    );
                    let mut r = RECT::default();
                    let _ = GetWindowRect(h, &mut r);
                    say!("  janela pedida de {width}x{height}: {r:?}");
                    let pictures: Vec<_> = (1..=3)
                        .map(|n| scene::bgra((width as u32, height as u32), n))
                        .collect();
                    tell.send(h.0 as isize).unwrap();
                    let mut current = (width, height);
                    let mut n = 0;
                    while !stop.load(SeqCst) {
                        let mut message = MSG::default();
                        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&message);
                        }
                        let now = *size.lock().unwrap();
                        if now != current {
                            say!(
                                "  novo tamanho {now:?}: {:?}",
                                SetWindowPos(
                                    h,
                                    None,
                                    0,
                                    0,
                                    now.0,
                                    now.1,
                                    SWP_NOZORDER | SWP_NOACTIVATE
                                )
                            );
                            current = now;
                        }
                        let info = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: width,
                                biHeight: -height,
                                biPlanes: 1,
                                biBitCount: 32,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        let dc = GetDC(Some(h));
                        SetDIBitsToDevice(
                            dc,
                            0,
                            0,
                            width as u32,
                            height as u32,
                            0,
                            0,
                            0,
                            height as u32,
                            pictures[n % 3].as_ptr().cast(),
                            &info,
                            DIB_RGB_COLORS,
                        );
                        ReleaseDC(Some(h), dc);
                        painted.fetch_add(1, SeqCst);
                        n += 1;
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    say!("  destruir a janela: {:?}", DestroyWindow(h));
                })
            };
            let h = HWND(handle.recv().unwrap() as *mut c_void);
            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .unwrap();
            let item: GraphicsCaptureItem = interop.CreateForWindow(h).unwrap();
            say!(
                "  item '{}' {:?}",
                item.DisplayName().unwrap().to_string_lossy(),
                item.Size()
            );
            let g = grab(item).unwrap();
            g.session.StartCapture().unwrap();
            let run = |what: &str, time: Duration| {
                let (start, first, drawn) =
                    (Instant::now(), g.slot.2.load(SeqCst), painted.load(SeqCst));
                let (mut ages, mut taken, mut last, mut sizes) =
                    (Vec::new(), 0, 0, BTreeSet::new());
                while start.elapsed() < time {
                    let guard = g.slot.0.lock().unwrap();
                    let (guard, _) = g
                        .slot
                        .1
                        .wait_timeout(guard, Duration::from_millis(100))
                        .unwrap();
                    if let Some((at, frame)) = guard.as_ref()
                        && *at != last
                    {
                        last = *at;
                        ages.push((now_100ns() - at) / 10);
                        taken += 1;
                        let c = frame.ContentSize().unwrap();
                        let access: IDirect3DDxgiInterfaceAccess =
                            frame.Surface().unwrap().cast().unwrap();
                        let t: ID3D11Texture2D = access.GetInterface().unwrap();
                        let mut d = D3D11_TEXTURE2D_DESC::default();
                        t.GetDesc(&mut d);
                        sizes.insert((c.Width, c.Height, d.Width, d.Height));
                    }
                }
                ages.sort();
                say!(
                    "  {what}: {} pinturas, {} quadros, {taken} pegos em {:?}; idade mediana {:?} us máx {:?}; tamanhos (conteúdo, textura) {sizes:?}",
                    painted.load(SeqCst) - drawn,
                    g.slot.2.load(SeqCst) - first,
                    start.elapsed(),
                    ages.get(ages.len() / 2),
                    ages.last()
                );
            };
            run("1920x1080", Duration::from_secs(3));
            *size.lock().unwrap() = (1280, 720);
            run("depois de diminuir", Duration::from_secs(2));
            let new = windows::Graphics::SizeInt32 {
                Width: 1280,
                Height: 720,
            };
            say!("  item agora: {:?}", g.item.Size());
            say!(
                "  Recreate: {:?}",
                g.pool
                    .Recreate(&g.winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 3, new)
            );
            run("depois de recriar", Duration::from_secs(2));
            let _ = ShowWindow(h, SW_MINIMIZE);
            run("minimizada", Duration::from_secs(1));
            let _ = ShowWindow(h, SW_RESTORE);
            run("restaurada", Duration::from_secs(1));
            stop.store(true, SeqCst);
            painter.join().unwrap();
            let start = Instant::now();
            while !g.closed.load(SeqCst) && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(1));
            }
            say!(
                "  item avisou que fechou: {} em {:?}",
                g.closed.load(SeqCst),
                start.elapsed()
            );
            say!(
                "  fechar depois: {:?} {:?}",
                g.session.Close(),
                g.pool.Close()
            );
        }
    }

    // ---------------------------------------------------------------- decodificador

    unsafe fn sample_of(bytes: &[u8], at: i64) -> Result<IMFSample> {
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(at)?;
        Ok(sample)
    }

    unsafe fn new_decoder(low: bool) -> Result<IMFTransform> {
        let mft: IMFTransform = CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
        if low {
            mft.cast::<ICodecAPI>()?
                .SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(1u32))?;
        }
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        mft.SetInputType(0, &input, 0)?;
        choose_nv12(&mft)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(mft)
    }

    unsafe fn choose_nv12(mft: &IMFTransform) -> Result<IMFMediaType> {
        for n in 0.. {
            let t = mft.GetOutputAvailableType(0, n)?;
            if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                mft.SetOutputType(0, &t, 0)?;
                return Ok(t);
            }
        }
        unreachable!()
    }

    /// O que sai depois de entrar um quadro, em texto.
    unsafe fn feed(mft: &IMFTransform, bytes: &[u8], at: i64) -> String {
        let mut out = Vec::new();
        match mft.ProcessInput(0, &sample_of(bytes, at).unwrap(), 0) {
            Ok(()) => {}
            Err(e) => out.push(format!("entrada {e}")),
        }
        for _ in 0..4 {
            let info = mft.GetOutputStreamInfo(0).unwrap();
            let sample = MFCreateSample().unwrap();
            sample
                .AddBuffer(&MFCreateMemoryBuffer(info.cbSize).unwrap())
                .unwrap();
            let mut data = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(Some(sample)),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0;
            let done = mft.ProcessOutput(0, &mut data, &mut status);
            let sample = ManuallyDrop::take(&mut data[0].pSample);
            drop(ManuallyDrop::take(&mut data[0].pEvents));
            match done {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    out.push("mais".into());
                    break;
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => match choose_nv12(mft) {
                    Ok(t) => {
                        let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap();
                        out.push(format!("formato {}x{}", size >> 32, size & 0xFFFF_FFFF));
                    }
                    Err(e) => out.push(format!("formato {e}")),
                },
                Err(e) => {
                    out.push(format!("saída {e}"));
                    break;
                }
                Ok(()) => {
                    let sample = sample.unwrap();
                    let t = mft.GetOutputCurrentType(0).unwrap();
                    let fsize = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap();
                    let (stride, rows) = ((fsize >> 32) as usize, (fsize & 0xFFFF_FFFF) as usize);
                    let mut area = MFVideoArea::default();
                    let raw = std::slice::from_raw_parts_mut(
                        (&mut area as *mut MFVideoArea).cast::<u8>(),
                        size_of::<MFVideoArea>(),
                    );
                    let _ = t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None);
                    let (w, h) = (area.Area.cx as u32, area.Area.cy as u32);
                    let buffer = sample.GetBufferByIndex(0).unwrap();
                    let (mut from, mut length) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut from, None, Some(&mut length)).unwrap();
                    let pixels = std::slice::from_raw_parts(from, length as usize);
                    let seen = if w > 0 {
                        scene::read((w, h), |x, y| nv12(pixels, stride, rows, x, y))
                    } else {
                        Err("sem recorte".into())
                    };
                    buffer.Unlock().unwrap();
                    out.push(format!(
                        "imagem {w}x{h} {seen:?} corrompida {:?} instante {:?} estado {:#x}",
                        sample.GetUINT32(&MFSampleExtension_FrameCorruption).ok(),
                        sample.GetSampleTime().ok(),
                        data[0].dwStatus
                    ));
                }
            }
        }
        out.join("; ")
    }

    fn decoders() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
            let plan = |size| Plan {
                size,
                fps: 30,
                bitrate: 4_000_000,
                low: true,
                frames: 14,
                rate: Some(0),
                level: true,
            };
            let frames = encode(&plan((640, 360))).unwrap();
            let large = encode(&plan((1280, 720))).unwrap();
            say!("== em ordem, baixa latência");
            let mft = new_decoder(true).unwrap();
            for (n, f) in frames.iter().enumerate() {
                let start = Instant::now();
                let what = feed(&mft, f, n as i64 * 333_333);
                say!("  {}: {what} ({:?})", n + 1, start.elapsed());
            }
            say!("== muda de tamanho no meio");
            for (n, f) in large.iter().enumerate().take(4) {
                say!(
                    "  {}: {}",
                    n + 1,
                    feed(&mft, f, 20_000_000 + n as i64 * 333_333)
                );
            }
            say!("== falta um quadro");
            let mft = new_decoder(true).unwrap();
            for n in [1, 2, 4, 5, 6, 7, 8] {
                say!("  {n}: {}", feed(&mft, &frames[n - 1], n as i64 * 333_333));
            }
            say!("== começa sem quadro-chave");
            let mft = new_decoder(true).unwrap();
            for n in [2, 3, 7, 8] {
                say!("  {n}: {}", feed(&mft, &frames[n - 1], n as i64 * 333_333));
            }
            say!("== quadro cortado, lixo e vazio");
            let mft = new_decoder(true).unwrap();
            say!("  1: {}", feed(&mft, &frames[0], 0));
            say!(
                "  2 pela metade: {}",
                feed(&mft, &frames[1][..frames[1].len() / 2], 1)
            );
            say!("  3: {}", feed(&mft, &frames[2], 2));
            say!("  lixo: {}", feed(&mft, &[0x55; 3000], 3));
            let mut noise = frames[3].clone();
            for (n, b) in noise.iter_mut().enumerate().skip(20) {
                *b ^= (n * 37) as u8;
            }
            say!("  4 com ruído: {}", feed(&mft, &noise, 4));
            say!("  5: {}", feed(&mft, &frames[4], 5));
            say!("  7, sozinho: {}", feed(&mft, &frames[6], 6));
            say!("  8: {}", feed(&mft, &frames[7], 7));
            say!("== sem o recorte de reordenação no SPS não medido aqui; sem baixa latência");
            let mft = new_decoder(false).unwrap();
            for n in 1..=6 {
                say!("  {n}: {}", feed(&mft, &frames[n - 1], n as i64 * 333_333));
            }
            say!("== com o WARP");
            let mft = new_decoder(true).unwrap();
            let (device, _, _) = device(D3D_DRIVER_TYPE_HARDWARE, false).unwrap();
            let _ = device
                .cast::<ID3D11Multithread>()
                .unwrap()
                .SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager).unwrap();
            let manager = manager.unwrap();
            say!("  gerente: {:?}", manager.ResetDevice(&device, token));
            say!(
                "  dar ao decodificador: {:?}",
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
            );
            for n in 1..=3 {
                say!("  {n}: {}", feed(&mft, &frames[n - 1], n as i64 * 333_333));
            }
        }
    }

    // ---------------------------------------------------------------- shader

    const HLSL: &str = r#"
Texture2D source : register(t0);
SamplerState smooth : register(s0);
cbuffer Plan : register(b0) { float2 spread; float2 luma; float white; float3 none; };
struct Corner { float4 position : SV_Position; float2 at : TEXCOORD; };
Corner corner(uint n : SV_VertexID) {
    Corner c;
    c.at = float2((n << 1) & 2, n & 2);
    c.position = float4(c.at * float2(2, -2) + float2(-1, 1), 0, 1);
    return c;
}
float3 look(float2 at) {
    float3 c = source.Sample(smooth, at).rgb;
    if (white > 0) {
        c = saturate(c / white);
        c = c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055;
    }
    return c;
}
float3 around(float2 at, float2 by) {
    return (look(at - by) + look(at + by) + look(at + float2(by.x, -by.y)) + look(at + float2(-by.x, by.y))) / 4;
}
static const float3 weights = float3(0.2126, 0.7152, 0.0722);
float light(Corner c) : SV_Target {
    return (16 + 219 * dot(around(c.at, spread), weights)) / 255;
}
float2 color(Corner c) : SV_Target {
    float3 rgb = around(c.at - float2(luma.x / 2, 0), luma / 2);
    float y = dot(rgb, weights);
    return (128 + 224 * float2((rgb.b - y) / 1.8556, (rgb.r - y) / 1.5748)) / 255;
}
"#;

    unsafe fn compile(entry: PCSTR, target: PCSTR) -> std::result::Result<Vec<u8>, String> {
        let (mut code, mut errors) = (None, None);
        let done = D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        let bytes = |blob: &ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
                .to_vec()
        };
        match (done, code) {
            (Ok(()), Some(code)) => Ok(bytes(&code)),
            (done, _) => Err(format!(
                "{done:?} {}",
                errors
                    .map(|e| String::from_utf8_lossy(&bytes(&e)).to_string())
                    .unwrap_or_default()
            )),
        }
    }

    fn shader() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
            let (device, context, _) = device(D3D_DRIVER_TYPE_HARDWARE, false).unwrap();
            for (name, format) in [
                ("NV12", DXGI_FORMAT_NV12),
                ("R8", DXGI_FORMAT_R8_UNORM),
                ("R8G8", DXGI_FORMAT_R8G8_UNORM),
                ("BGRA8", DXGI_FORMAT_B8G8R8A8_UNORM),
                ("RGBA16F", DXGI_FORMAT_R16G16B16A16_FLOAT),
            ] {
                say!("  {name}: {:x?}", device.CheckFormatSupport(format));
            }
            let start = Instant::now();
            let codes = [
                compile(s!("corner"), s!("vs_5_0")),
                compile(s!("light"), s!("ps_5_0")),
                compile(s!("color"), s!("ps_5_0")),
            ];
            say!("  compilar: {:?}", start.elapsed());
            let mut good = Vec::new();
            for c in codes {
                match c {
                    Ok(c) => good.push(c),
                    Err(e) => {
                        say!("  {e}");
                        return;
                    }
                }
            }
            say!(
                "  tamanhos: {:?}",
                good.iter().map(Vec::len).collect::<Vec<_>>()
            );
            let mut corner = None;
            device
                .CreateVertexShader(&good[0], None, Some(&mut corner))
                .unwrap();
            let (mut light, mut color) = (None, None);
            device
                .CreatePixelShader(&good[1], None, Some(&mut light))
                .unwrap();
            device
                .CreatePixelShader(&good[2], None, Some(&mut color))
                .unwrap();
            for (from, to) in [
                ((1920, 1080), (1920, 1080)),
                ((2560, 1440), (1920, 1080)),
                ((3840, 2160), (1920, 1080)),
                ((1024, 768), (1024, 768)),
            ] {
                let picture = scene::bgra(from, 0x1234_5678);
                let source = texture(
                    &device,
                    from,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    D3D11_USAGE_DEFAULT,
                    D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    0,
                    Some((&picture, from.0 * 4)),
                )
                .unwrap();
                let target = texture(
                    &device,
                    to,
                    DXGI_FORMAT_NV12,
                    D3D11_USAGE_DEFAULT,
                    D3D11_BIND_RENDER_TARGET.0 as u32,
                    0,
                    None,
                );
                let target = match target {
                    Ok(t) => t,
                    Err(e) => {
                        say!("  textura NV12: {e}");
                        return;
                    }
                };
                let view = |format| {
                    let mut out = None;
                    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                        },
                    };
                    let done = device.CreateRenderTargetView(&target, Some(&desc), Some(&mut out));
                    if let Err(e) = done {
                        say!("  vista {format:?}: {e}");
                    }
                    out
                };
                let views = [view(DXGI_FORMAT_R8_UNORM), view(DXGI_FORMAT_R8G8_UNORM)];
                if views.iter().any(Option::is_none) {
                    return;
                }
                let mut resource = None;
                device
                    .CreateShaderResourceView(&source, None, Some(&mut resource))
                    .unwrap();
                let mut sampler = None;
                device
                    .CreateSamplerState(
                        &D3D11_SAMPLER_DESC {
                            Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                            MaxLOD: f32::MAX,
                            ..Default::default()
                        },
                        Some(&mut sampler),
                    )
                    .unwrap();
                let ratio = from.0 as f32 / to.0 as f32;
                let spread = if ratio < 2.0 {
                    (ratio - 1.0) / 2.0
                } else {
                    ratio / 4.0
                };
                let plan: [f32; 8] = [
                    spread / from.0 as f32,
                    spread / from.1 as f32,
                    1.0 / to.0 as f32,
                    1.0 / to.1 as f32,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ];
                let mut constants = None;
                device
                    .CreateBuffer(
                        &D3D11_BUFFER_DESC {
                            ByteWidth: 32,
                            Usage: D3D11_USAGE_IMMUTABLE,
                            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                            ..Default::default()
                        },
                        Some(&D3D11_SUBRESOURCE_DATA {
                            pSysMem: plan.as_ptr().cast(),
                            ..Default::default()
                        }),
                        Some(&mut constants),
                    )
                    .unwrap();
                let draw = || {
                    context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    context.VSSetShader(corner.as_ref(), None);
                    context.PSSetShaderResources(0, Some(&[resource.clone()]));
                    context.PSSetSamplers(0, Some(&[sampler.clone()]));
                    context.PSSetConstantBuffers(0, Some(&[constants.clone()]));
                    for (view, shader, half) in [(&views[0], &light, 1), (&views[1], &color, 2)] {
                        context.OMSetRenderTargets(Some(&[view.clone()]), None);
                        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                            Width: (to.0 / half) as f32,
                            Height: (to.1 / half) as f32,
                            MaxDepth: 1.0,
                            ..Default::default()
                        }]));
                        context.PSSetShader(shader.as_ref(), None);
                        context.Draw(3, 0);
                    }
                };
                let mut times = Vec::new();
                let mut last = None;
                for _ in 0..15 {
                    let start = Instant::now();
                    draw();
                    last = Some(read_back(&device, &context, &target).unwrap());
                    times.push(start.elapsed());
                }
                times.sort();
                let (bytes, stride, _) = last.unwrap();
                let seen = scene::read(to, |x, y| nv12(&bytes, stride, to.1 as usize, x, y));
                let mut worst = 0;
                for y in (0..to.1).step_by(3) {
                    for x in (0..to.0).step_by(3) {
                        if from == to {
                            let l = scene::pixel(x, y, to, 0x1234_5678);
                            let e = 16.0
                                + (0.2126 * f32::from(l[0])
                                    + 0.7152 * f32::from(l[1])
                                    + 0.0722 * f32::from(l[2]))
                                    * 219.0
                                    / 255.0;
                            let got = f32::from(bytes[y as usize * stride + x as usize]);
                            worst = worst.max((got - e).abs().round() as i32);
                        }
                    }
                }
                say!(
                    "  {from:?} → {to:?}: cena {:x?}, maior erro de luz {worst}, desenhar e ler: mediana {:?}, p95 {:?}",
                    seen,
                    times[7],
                    times[14]
                );
                // O codificador em software lê uma textura?
                let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &target, 0, false);
                match buffer {
                    Err(e) => say!("  buffer DXGI: {e}"),
                    Ok(buffer) => {
                        let start = Instant::now();
                        let (mut at, mut max, mut len) = (std::ptr::null_mut(), 0, 0);
                        let r = buffer.Lock(&mut at, Some(&mut max), Some(&mut len));
                        say!(
                            "  buffer DXGI: Lock {r:?} em {:?}, máx {max}, tem {len}",
                            start.elapsed()
                        );
                        if r.is_ok() {
                            let _ = buffer.Unlock();
                        }
                        if let Ok(two) = buffer.cast::<IMF2DBuffer>() {
                            let start = Instant::now();
                            let (mut at, mut pitch) = (std::ptr::null_mut(), 0);
                            let r = two.Lock2D(&mut at, &mut pitch);
                            say!(
                                "  buffer DXGI: Lock2D {r:?} em {:?}, passo {pitch}, contíguo {:?}",
                                start.elapsed(),
                                two.GetContiguousLength()
                            );
                            if r.is_ok() {
                                let _ = two.Unlock2D();
                            }
                        }
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- donas

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Owner {
        Empty,
        Layered,
        LayeredSmall,
        Offscreen,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Way {
        Cancel,
        Destroy,
        Hide,
        CloseFrame,
        EndThread,
        CloseOwner,
    }

    fn pick2(owner: Owner) -> Picking {
        let (send, result) = mpsc::channel();
        let (tell, handle) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED).unwrap();
            let (_, r) = primary();
            let (ex, rect) = match owner {
                Owner::Empty => (WS_EX_TOOLWINDOW, RECT::default()),
                Owner::Layered => (
                    WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                    RECT {
                        left: r.right / 4,
                        top: r.bottom / 4,
                        right: r.right * 3 / 4,
                        bottom: r.bottom * 3 / 4,
                    },
                ),
                Owner::LayeredSmall => (
                    WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                    RECT {
                        left: r.right / 2,
                        top: r.bottom / 2,
                        right: r.right / 2 + 1,
                        bottom: r.bottom / 2 + 1,
                    },
                ),
                Owner::Offscreen => (
                    WS_EX_TOOLWINDOW,
                    RECT {
                        left: -3000,
                        top: -3000,
                        right: -2900,
                        bottom: -2900,
                    },
                ),
            };
            let h = window(w!("Kluser KVM"), ex, WS_POPUP, rect);
            if ex.0 & WS_EX_LAYERED.0 != 0 {
                SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).unwrap();
            }
            let _ = ShowWindow(h, SW_SHOW);
            say!("  à frente: {:?}", SetForegroundWindow(h));
            let picker = GraphicsCapturePicker::new().unwrap();
            picker
                .cast::<IInitializeWithWindow>()
                .unwrap()
                .Initialize(h)
                .unwrap();
            let op = picker.PickSingleItemAsync().unwrap();
            op.when(move |r| {
                let _ = send.send(r.map_err(|e| format!("{e} ({:?})", e.code())));
            })
            .unwrap();
            tell.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                match m.message {
                    WM_CANCEL => say!("  Cancel: {:?}", op.Cancel()),
                    WM_DESTROY_OWNER => say!("  DestroyWindow: {:?}", DestroyWindow(h)),
                    WM_HIDE => say!("  ShowWindow: {:?}", ShowWindow(h, SW_HIDE)),
                    WM_LEAVE => break,
                    _ => {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                }
            }
            drop((op, picker));
            RoUninitialize();
            say!("  a thread acabou");
        });
        let owner = handle.recv().unwrap();
        Picking {
            thread,
            owner,
            result,
        }
    }

    const WM_HIDE: u32 = WM_APP + 3;
    const WM_LEAVE: u32 = WM_APP + 4;

    fn class_of(window: HWND) -> String {
        let mut class = [0u16; 200];
        unsafe {
            GetClassNameW(window, &mut class);
        }
        text(&class)
    }

    fn owners() {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        }
        for (owner, way) in [
            (Owner::Empty, Way::Destroy),
            (Owner::Layered, Way::Destroy),
            (Owner::Layered, Way::Hide),
            (Owner::Layered, Way::EndThread),
            (Owner::LayeredSmall, Way::CloseOwner),
            (Owner::Offscreen, Way::CloseFrame),
            (Owner::Layered, Way::Cancel),
        ] {
            say!("== dona {owner:?}, fechar por {way:?}");
            let before = visible();
            let picking = pick2(owner);
            let mut known = BTreeSet::new();
            let mut opened: Vec<HWND> = Vec::new();
            let start = Instant::now();
            let mut ended = None;
            while start.elapsed() < Duration::from_millis(3500) {
                for w in news(&before, &mut known) {
                    let class = class_of(w);
                    if matches!(
                        class.as_str(),
                        "ApplicationFrameWindow"
                            | "Windows.UI.Core.CoreWindow"
                            | "ProxyModalWindow"
                            | "Kluser KVM"
                    ) {
                        say!("  aos {:?}: {}", start.elapsed(), describe(w));
                    }
                    opened.push(w);
                }
                if let Ok(result) = picking.result.try_recv() {
                    say!("  acabou sozinho aos {:?}: {result:?}", start.elapsed());
                    ended = Some(());
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let frames: Vec<HWND> = opened
                .iter()
                .copied()
                .filter(|w| class_of(*w) == "ApplicationFrameWindow")
                .collect();
            for f in &frames {
                say!("  moldura agora: {}", describe(*f));
            }
            unsafe {
                say!("  em primeiro plano: {}", class_of(GetForegroundWindow()));
                let h = HWND(picking.owner as *mut c_void);
                let post = |m| {
                    let _ = PostMessageW(Some(h), m, WPARAM(0), LPARAM(0));
                };
                match way {
                    Way::Cancel => post(WM_CANCEL),
                    Way::Destroy => post(WM_DESTROY_OWNER),
                    Way::Hide => post(WM_HIDE),
                    Way::EndThread => post(WM_LEAVE),
                    Way::CloseOwner => post(WM_CLOSE),
                    Way::CloseFrame => {
                        for f in &frames {
                            say!(
                                "  WM_CLOSE: {:?}",
                                PostMessageW(Some(*f), WM_CLOSE, WPARAM(0), LPARAM(0))
                            );
                        }
                    }
                }
            }
            let wait = |what: &str, time: Duration| {
                let start = Instant::now();
                let (mut gone, mut result) = (None, None);
                while start.elapsed() < time && (gone.is_none() || result.is_none()) {
                    if gone.is_none()
                        && !frames
                            .iter()
                            .any(|f| unsafe { IsWindowVisible(*f).as_bool() })
                    {
                        gone = Some(start.elapsed());
                    }
                    if result.is_none()
                        && let Ok(r) = picking.result.try_recv()
                    {
                        result = Some((start.elapsed(), format!("{r:?}")));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                say!("  {what}: moldura sumiu {gone:?}; resultado {result:?}");
                gone.is_some()
            };
            if ended.is_none() && !wait("depois de fechar", Duration::from_secs(3)) {
                for f in &frames {
                    unsafe {
                        let _ = PostMessageW(Some(*f), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                wait("depois de WM_CLOSE na moldura", Duration::from_secs(3));
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(picking.owner as *mut c_void)),
                    WM_DESTROY_OWNER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
