use super::{COUNT, SIDE, Scene, TEXTURE_BYTES, TEXTURE_SIDE, running};
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::*, *},
        Direct3D11::*,
        Dxgi::{Common::*, *},
    },
    core::{Interface, PCSTR, s},
};
type Win<T> = windows::core::Result<T>;

fn selected(key: &str) -> Result<(IDXGIAdapter1, DXGI_ADAPTER_DESC1), String> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("DXGI: {e}"))?;
        for i in 0.. {
            let adapter = match factory.EnumAdapters1(i) {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => {
                    return Err(crate::i18n::fmt_tr(
                        "Перечисление адаптеров DXGI: {0}",
                        &[e.to_string()],
                    ));
                }
            };
            let d = adapter.GetDesc1().map_err(|e| e.to_string())?;
            let id = format!(
                "gpu-0x{:08x}_0x{:08x}",
                d.AdapterLuid.HighPart as u32, d.AdapterLuid.LowPart
            );
            if id == key && d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                return Ok((adapter, d));
            }
        }
    }
    Err("Выбранный аппаратный адаптер DXGI недоступен.".into())
}
pub(super) fn compile(src: &[u8], entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob, String> {
    let (mut code, mut errors) = (None, None);
    let result = unsafe {
        D3DCompile(
            src.as_ptr().cast(),
            src.len(),
            s!("TM 3D v1"),
            None,
            None,
            entry,
            profile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = result {
        let detail = errors
            .as_ref()
            .map(|b| {
                String::from_utf8_lossy(blob(b))
                    .trim_end_matches('\0')
                    .to_owned()
            })
            .unwrap_or_default();
        return Err(crate::i18n::fmt_tr(
            "Компиляция шейдера: {0} {1}",
            &[e.to_string(), detail.to_string()],
        ));
    }
    code.ok_or_else(|| "Компилятор не вернул шейдер.".into())
}
pub(super) fn blob(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) }
}
pub(super) fn output<T>(create: impl FnOnce(*mut Option<T>) -> Win<()>) -> Win<T> {
    let mut result = None;
    create(&mut result)?;
    result.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_POINTER))
}
fn texture(
    dev: &ID3D11Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
    data: Option<&[u32]>,
) -> Win<ID3D11Texture2D> {
    let [width, height] = size;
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
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let init = data.map(|pixels| {
        assert_eq!(format, DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(pixels.len(), width as usize * height as usize);
        D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            ..Default::default()
        }
    });
    output(|out| unsafe {
        dev.CreateTexture2D(&desc, init.as_ref().map(std::ptr::from_ref), Some(out))
    })
}

pub(super) struct Renderer {
    pub(super) dev: ID3D11Device,
    pub(super) ctx: ID3D11DeviceContext,
    adapter: Option<IDXGIAdapter3>,
    pub(super) color: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    depth: ID3D11DepthStencilView,
    poses: ID3D11Texture2D,
    atlas: ID3D11Texture2D,
    scratch: ID3D11Texture2D,
    material: ID3D11ShaderResourceView,
    disjoint: ID3D11Query,
    start: ID3D11Query,
    finish: ID3D11Query,
    stats: ID3D11Query,
}
impl Renderer {
    pub fn new(
        key: &str,
        size: [u32; 2],
        stop: &AtomicBool,
    ) -> Result<(Self, DXGI_ADAPTER_DESC1), String> {
        let (adapter, desc) = selected(key)?;
        if let Ok(a) = adapter.cast::<IDXGIAdapter3>() {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if unsafe { a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }
                .is_ok()
                && info.Budget > 0
                && info.Budget.saturating_sub(info.CurrentUsage)
                    < 2 * TEXTURE_BYTES
                        + u64::from(size[0]) * u64::from(size[1]) * 8
                        + (COUNT * 16) as u64
            {
                return Err(
                    "Не хватает бюджета памяти GPU для двух текстур 64 МиБ и буферов кадра.".into(),
                );
            }
        }
        let src = include_bytes!("scene.hlsl");
        let vs = compile(src, s!("vs_main"), s!("vs_5_0"))?;
        let ps = compile(src, s!("ps_main"), s!("ps_5_0"))?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact((TEXTURE_BYTES / 4) as usize)
            .map_err(|_| "Не удалось выделить 64 МиБ для текстуры.")?;
        let mut seed = 0x85ebca6bu32;
        for _ in 0..TEXTURE_SIDE {
            running(stop)?;
            for _ in 0..TEXTURE_SIDE {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                pixels.push(seed);
            }
        }
        let renderer =
            Self::create(&adapter, size, blob(&vs), blob(&ps), &pixels).map_err(|e| {
                crate::i18n::fmt_tr("Direct3D 11 (требуется FL 11_0): {0}", &[e.to_string()])
            })?;
        Ok((renderer, desc))
    }
    pub fn budget(&self) -> Result<DXGI_QUERY_VIDEO_MEMORY_INFO, String> {
        let adapter = self
            .adapter
            .as_ref()
            .ok_or("Драйвер не предоставляет локальный бюджет DXGI.")?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }
            .map_err(|e| crate::i18n::fmt_tr("Бюджет видеопамяти DXGI: {0}", &[e.to_string()]))?;
        if info.Budget == 0 {
            return Err("Локальный бюджет видеопамяти неизвестен.".into());
        }
        Ok(info)
    }
    fn create(
        adapter: &IDXGIAdapter1,
        size: [u32; 2],
        vs: &[u8],
        ps: &[u8],
        pixels: &[u32],
    ) -> Win<Self> {
        unsafe {
            let mut context = None;
            let dev = output(|out| {
                D3D11CreateDevice(
                    adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    Default::default(),
                    D3D11_CREATE_DEVICE_FLAG(0),
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(out),
                    None,
                    Some(&mut context),
                )
            })?;
            let ctx = context.ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_POINTER)
            })?;
            let color = texture(
                &dev,
                size,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D11_BIND_RENDER_TARGET,
                None,
            )?;
            let z = texture(
                &dev,
                size,
                DXGI_FORMAT_D32_FLOAT,
                D3D11_BIND_DEPTH_STENCIL,
                None,
            )?;
            let target = output(|p| dev.CreateRenderTargetView(&color, None, Some(p)))?;
            let depth = output(|p| dev.CreateDepthStencilView(&z, None, Some(p)))?;
            let atlas = texture(
                &dev,
                [TEXTURE_SIDE; 2],
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D11_BIND_SHADER_RESOURCE,
                Some(pixels),
            )?;
            let scratch = texture(
                &dev,
                [TEXTURE_SIDE; 2],
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D11_BIND_SHADER_RESOURCE,
                None,
            )?;
            let material = output(|p| dev.CreateShaderResourceView(&atlas, None, Some(p)))?;
            let poses = texture(
                &dev,
                [SIDE as u32; 2],
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                D3D11_BIND_SHADER_RESOURCE,
                None,
            )?;
            let transforms = output(|p| dev.CreateShaderResourceView(&poses, None, Some(p)))?;
            let vertex = output(|p| dev.CreateVertexShader(vs, None, Some(p)))?;
            let pixel = output(|p| dev.CreatePixelShader(ps, None, Some(p)))?;
            let sampler = output(|p| {
                dev.CreateSamplerState(
                    &D3D11_SAMPLER_DESC {
                        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                        AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                        AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
                        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
                        ComparisonFunc: D3D11_COMPARISON_NEVER,
                        MaxAnisotropy: 1,
                        ..Default::default()
                    },
                    Some(p),
                )
            })?;
            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), &depth);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: size[0] as f32,
                Height: size[1] as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&vertex, None);
            ctx.VSSetShaderResources(0, Some(&[Some(transforms)]));
            ctx.PSSetShader(&pixel, None);
            ctx.PSSetSamplers(0, Some(&[Some(sampler)]));
            let query = |ty| {
                output(|p| {
                    dev.CreateQuery(
                        &D3D11_QUERY_DESC {
                            Query: ty,
                            MiscFlags: 0,
                        },
                        Some(p),
                    )
                })
            };
            let result = Self {
                dev: dev.clone(),
                adapter: adapter.cast().ok(),
                ctx,
                color,
                target,
                depth,
                poses,
                atlas,
                scratch,
                material,
                disjoint: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                start: query(D3D11_QUERY_TIMESTAMP)?,
                finish: query(D3D11_QUERY_TIMESTAMP)?,
                stats: query(D3D11_QUERY_PIPELINE_STATISTICS)?,
            };
            result.bind_material(true);
            Ok(result)
        }
    }
    pub fn upload(&self, scene: &Scene) {
        debug_assert_eq!(scene.poses.len(), COUNT);
        unsafe {
            self.ctx.UpdateSubresource(
                &self.poses,
                0,
                None,
                scene.poses.as_ptr().cast(),
                (SIDE * 16) as u32,
                0,
            );
        }
    }
    pub fn bind_material(&self, enabled: bool) {
        unsafe {
            self.ctx
                .PSSetShaderResources(1, Some(&[enabled.then(|| self.material.clone())]));
        }
    }
    pub fn draw(&self) {
        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.target, &[0.02, 0.02, 0.03, 1.]);
            self.ctx
                .ClearDepthStencilView(&self.depth, D3D11_CLEAR_DEPTH.0, 1., 0);
            self.ctx.DrawInstanced(36, COUNT as u32, 0, 0);
        }
    }
    pub fn copy(&self, i: u32) {
        unsafe {
            if i.is_multiple_of(2) {
                self.ctx.CopyResource(&self.scratch, &self.atlas);
            } else {
                self.ctx.CopyResource(&self.atlas, &self.scratch);
            }
        }
    }
    fn begin(&self, q: &ID3D11Query) {
        unsafe {
            self.ctx.Begin(q);
        }
    }
    fn end(&self, q: &ID3D11Query) {
        unsafe {
            self.ctx.End(q);
        }
    }
    fn flush(&self) {
        unsafe {
            self.ctx.Flush();
        }
    }
    pub fn start_timing(&self) {
        self.begin(&self.disjoint);
        self.end(&self.start);
    }
    pub fn finish_timing(&self, stop: &AtomicBool) -> Result<Option<f64>, String> {
        self.end(&self.finish);
        self.end(&self.disjoint);
        self.flush();
        let clock: D3D11_QUERY_DATA_TIMESTAMP_DISJOINT = self.read(&self.disjoint, stop)?;
        if clock.Disjoint.as_bool() || clock.Frequency == 0 {
            return Ok(None);
        }
        let a: u64 = self.read(&self.start, stop)?;
        let b: u64 = self.read(&self.finish, stop)?;
        Ok(b.checked_sub(a)
            .filter(|dt| *dt > 0)
            .map(|dt| dt as f64 / clock.Frequency as f64))
    }
    pub fn check_frame(&self, stop: &AtomicBool) -> Result<(), String> {
        self.upload(&Scene::new());
        self.begin(&self.stats);
        self.draw();
        self.end(&self.stats);
        self.flush();
        let stats: D3D11_QUERY_DATA_PIPELINE_STATISTICS = self.read(&self.stats, stop)?;
        if stats.IAPrimitives != COUNT as u64 * 12 || stats.PSInvocations == 0 {
            return Err("Контрольный кадр не прошёл проверку геометрии и пикселей.".into());
        }
        Ok(())
    }
    fn read<T: Default>(&self, q: &ID3D11Query, stop: &AtomicBool) -> Result<T, String> {
        // The projected GetData maps S_FALSE to Ok(()). Only S_OK means the GPU has finished.
        let at = Instant::now();
        let mut value = T::default();
        loop {
            running(stop)?;
            let hr = unsafe {
                (Interface::vtable(&self.ctx).GetData)(
                    self.ctx.as_raw(),
                    q.as_raw(),
                    (&raw mut value).cast(),
                    size_of::<T>() as u32,
                    D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                )
            };
            match hr.0 {
                0 => return Ok(value),
                1 if at.elapsed() < Duration::from_secs(5) => std::thread::yield_now(),
                1 => {
                    return Err(crate::i18n::tr("GPU не завершил пакет кадров за 5 секунд.").into());
                }
                _ => {
                    return Err(crate::i18n::fmt_tr(
                        "Ожидание GPU: {0}",
                        &[windows::core::Error::from_hresult(hr).to_string()],
                    ));
                }
            }
        }
    }
}
