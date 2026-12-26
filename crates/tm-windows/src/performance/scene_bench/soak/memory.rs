use super::{BLOCK_BYTES, Renderer, running};
use crate::performance::scene_bench::renderer::{blob, compile, output};
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::{Common::DXGI_FORMAT_UNKNOWN, DXGI_ERROR_WAS_STILL_DRAWING},
    },
    core::{Result as Win, s},
};

fn buffer(
    dev: &ID3D11Device,
    bytes: u32,
    stride: u32,
) -> Win<(ID3D11Buffer, ID3D11UnorderedAccessView)> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: stride,
        ..Default::default()
    };
    let buf = output(|out| unsafe { dev.CreateBuffer(&desc, None, Some(out)) })?;
    let view = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D11_BUFFER_UAV {
                FirstElement: 0,
                NumElements: bytes / stride,
                Flags: 0,
            },
        },
    };
    let uav = output(|out| unsafe { dev.CreateUnorderedAccessView(&buf, Some(&view), Some(out)) })?;
    Ok((buf, uav))
}
pub(super) struct Pool {
    shader: ID3D11ComputeShader,
    params: ID3D11Buffer,
    error: ID3D11Buffer,
    errors: ID3D11UnorderedAccessView,
    staging: ID3D11Buffer,
    blocks: Vec<ID3D11UnorderedAccessView>,
}
impl Pool {
    pub fn new(r: &Renderer) -> Result<Self, String> {
        let bytecode = compile(include_bytes!("../vram.hlsl"), s!("exercise"), s!("cs_5_0"))?;
        Self::create(&r.dev, blob(&bytecode))
            .map_err(|e| crate::i18n::fmt_tr("Подготовка проверки VRAM: {0}", &[e.to_string()]))
    }
    fn create(dev: &ID3D11Device, bytecode: &[u8]) -> Win<Self> {
        let shader = output(|out| unsafe { dev.CreateComputeShader(bytecode, None, Some(out)) })?;
        let (error, errors) = buffer(dev, 4, 4)?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let params = output(|out| unsafe { dev.CreateBuffer(&desc, None, Some(out)) })?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let staging = output(|out| unsafe { dev.CreateBuffer(&desc, None, Some(out)) })?;
        Ok(Self {
            shader,
            params,
            error,
            errors,
            staging,
            blocks: vec![],
        })
    }
    pub fn allocate(&mut self, r: &Renderer, stop: &AtomicBool) -> Result<(), String> {
        let (_, view) = buffer(&r.dev, BLOCK_BYTES as u32, 16)
            .map_err(|e| crate::i18n::fmt_tr("Выделение блока VRAM: {0}", &[e.to_string()]))?;
        let index = self.blocks.len();
        self.blocks.push(view);
        self.exercise(&r.ctx, index, 0, true, stop)
    }
    pub fn exercise(
        &self,
        ctx: &ID3D11DeviceContext,
        index: usize,
        epoch: u32,
        init: bool,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let params = [index as u32, epoch, u32::from(init), 0];
        // The staging copy also fences the preceding render/upload and the entire block dispatch.
        unsafe {
            ctx.UpdateSubresource(&self.params, 0, None, params.as_ptr().cast(), 0, 0);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            ctx.CSSetShader(&self.shader, None);
            ctx.ClearUnorderedAccessViewUint(&self.errors, &[u32::MAX; 4]);
            let views = [Some(self.blocks[index].clone()), Some(self.errors.clone())];
            ctx.CSSetUnorderedAccessViews(0, 2, Some(views.as_ptr()), None);
            ctx.Dispatch((BLOCK_BYTES / (16 * 256)) as u32, 1, 1);
            ctx.CSSetUnorderedAccessViews(0, 2, Some([None, None].as_ptr()), None);
            ctx.CopyResource(&self.staging, &self.error);
            ctx.Flush();
        }
        let start = Instant::now();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            running(stop)?;
            match unsafe {
                ctx.Map(
                    &self.staging,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            } {
                Ok(()) => break,
                Err(e)
                    if e.code() == DXGI_ERROR_WAS_STILL_DRAWING
                        && start.elapsed() < Duration::from_secs(5) =>
                {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => {
                    return Err(crate::i18n::fmt_tr(
                        "GPU не завершил проверку блока {0}: {1}",
                        &[index.to_string(), e.to_string()],
                    ));
                }
            }
        }
        let word = unsafe {
            let word = mapped.pData.cast::<u32>().read_unaligned();
            ctx.Unmap(&self.staging, 0);
            word
        };
        if word != u32::MAX {
            let offset = index as u64 * BLOCK_BYTES + u64::from(word) * 4;
            return Err(crate::i18n::fmt_tr(
                "Несовпадение данных VRAM: байт {0}, проход {1}.",
                &[format!("{offset:#x}"), (epoch + 1).to_string()],
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};

    #[test]
    fn checker_detects_a_changed_word_at_the_end_of_the_second_block() {
        let mut ctx = None;
        let dev = output(|out| unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(out),
                None,
                Some(&mut ctx),
            )
        })
        .unwrap();
        let ctx = ctx.unwrap();
        let shader = compile(include_bytes!("../vram.hlsl"), s!("exercise"), s!("cs_5_0")).unwrap();
        let mut pool = Pool::create(&dev, blob(&shader)).unwrap();
        let (buf, view) = buffer(&dev, BLOCK_BYTES as u32, 16).unwrap();
        // The shader's logical block index contributes to the expected pattern and reported address.
        pool.blocks = vec![view.clone(), view];
        let stop = AtomicBool::new(false);
        pool.exercise(&ctx, 1, 0, true, &stop).unwrap();
        pool.exercise(&ctx, 1, 0, false, &stop).unwrap();
        let range = D3D11_BOX {
            left: BLOCK_BYTES as u32 - 16,
            right: BLOCK_BYTES as u32,
            top: 0,
            bottom: 1,
            front: 0,
            back: 1,
        };
        unsafe {
            ctx.UpdateSubresource(&buf, 0, Some(&range), [0u32; 4].as_ptr().cast(), 0, 0);
        }
        let err = pool.exercise(&ctx, 1, 1, false, &stop).unwrap_err();
        assert!(
            err.contains("0x7fffff0") && err.contains("проход 2"),
            "{err}"
        );
    }
}
