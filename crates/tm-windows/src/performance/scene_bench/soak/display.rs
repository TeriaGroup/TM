use super::{Renderer, window::Window};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D11::ID3D11Texture2D,
            Dxgi::{Common::*, *},
        },
    },
    core::{Interface, Result as Win},
};

pub(super) struct Display<'a> {
    window: &'a Window,
    chain: IDXGISwapChain1,
    buffer: ID3D11Texture2D,
    next_frame: Instant,
}
impl<'a> Display<'a> {
    pub fn new(r: &Renderer, window: &'a Window) -> Win<Self> {
        unsafe {
            let dxgi: IDXGIDevice = r.dev.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let mut source = Default::default();
            r.color.GetDesc(&mut source);
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: source.Width,
                Height: source.Height,
                Format: source.Format,
                SampleDesc: source.SampleDesc,
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let hwnd = HWND(window.surface);
            let chain = factory.CreateSwapChainForHwnd(&r.dev, hwnd, &desc, None, None)?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            let buffer = chain.GetBuffer(0)?;
            Ok(Self {
                window,
                chain,
                buffer,
                next_frame: Instant::now(),
            })
        }
    }
    pub fn present(&mut self, r: &Renderer) -> Result<bool, String> {
        let now = Instant::now();
        if now < self.next_frame {
            return Ok(false);
        }
        self.next_frame = now + Duration::from_micros(16_667);
        if self.window.minimized() {
            return Ok(false);
        }
        unsafe {
            r.ctx.CopyResource(&self.buffer, &r.color);
            let hr = self.chain.Present(1, DXGI_PRESENT_DO_NOT_WAIT);
            if hr == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(false);
            }
            hr.ok()
                .map_err(|e| crate::i18n::fmt_tr("Вывод сцены на экран: {0}", &[e.to_string()]))?;
            Ok(hr == windows::Win32::Foundation::S_OK)
        }
    }
}
