use std::{
    collections::{HashMap, HashSet, VecDeque},
    mem::size_of,
    ptr::null_mut,
    sync::mpsc::{Receiver, SyncSender, channel, sync_channel},
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, PrivateExtractIconsW},
};

type IconResult = (String, i32, Option<ColorImage>);

pub(super) struct Icons {
    send: SyncSender<(String, i32, Context)>,
    receive: Receiver<IconResult>,
    pending: HashSet<String>,
    ready: HashMap<String, (i32, Option<TextureHandle>)>,
    order: VecDeque<String>,
}

impl Default for Icons {
    fn default() -> Self {
        let (send, requests) = sync_channel::<(String, i32, Context)>(48);
        let (results, receive) = channel();
        // Extraction may touch a slow drive. Only this thread reads executable resources.
        let _ = std::thread::Builder::new()
            .name("process-icons".into())
            .spawn(move || {
                for (path, side, ctx) in requests {
                    let image = extract(&path, side);
                    if results.send((path, side, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
            });
        Self {
            send,
            receive,
            pending: HashSet::new(),
            ready: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl Icons {
    pub fn collect(&mut self, ctx: &Context) {
        while let Ok((path, side, image)) = self.receive.try_recv() {
            self.pending.remove(&path);
            let texture = image.map(|i| ctx.load_texture(&path, i, TextureOptions::LINEAR));
            if self.ready.contains_key(&path) {
                self.order.retain(|p| p != &path);
            } else if self.order.len() >= 512
                && let Some(old) = self.order.pop_front()
            {
                self.ready.remove(&old);
            }
            self.order.push_back(path.clone());
            self.ready.insert(path, (side, texture));
        }
    }

    pub fn get(&mut self, path: Option<&str>, ctx: &Context) -> Option<TextureId> {
        let path = path?;
        let side = icon_side(ctx.pixels_per_point());
        let previous = self.ready.get(path);
        if let Some((size, image)) = previous
            && (*size >= side || image.is_none())
        {
            return image.as_ref().map(TextureHandle::id);
        }
        if !self.pending.contains(path)
            && self
                .send
                .try_send((path.to_owned(), side, ctx.clone()))
                .is_ok()
        {
            self.pending.insert(path.to_owned());
        }
        previous.and_then(|(_, image)| image.as_ref().map(TextureHandle::id))
    }
}

fn local_icon_source(path: &str) -> bool {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Path, PathBuf, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW};
    let mut parts = Path::new(path).components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    if !matches!(parts.next(), Some(Component::RootDir)) {
        return false;
    }
    let drive = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    // DRIVE_FIXED and DRIVE_RAMDISK. UNC paths, network mappings and reparse
    // points are skipped so a table refresh never resolves an icon over SMB.
    if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 3 | 6) {
        return false;
    }
    let mut current = PathBuf::from(format!("{}:\\", char::from(letter)));
    for part in parts {
        let Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        let Ok(meta) = std::fs::symlink_metadata(&current) else {
            return false;
        };
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

fn icon_side(scale: f32) -> i32 {
    [20, 24, 32, 40, 48, 64, 96, 128]
        .into_iter()
        .find(|&n| n as f32 >= 17. * scale)
        .unwrap_or(128)
}
fn extract(path: &str, side: i32) -> Option<ColorImage> {
    if !local_icon_source(path) {
        return None;
    }
    let path: Vec<_> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut icon = null_mut();
        let mut resource = 0;
        if PrivateExtractIconsW(path.as_ptr(), 0, side, side, &mut icon, &mut resource, 1, 0) != 1
            || icon.is_null()
        {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut result = None;
        if !dc.is_null() && !bitmap.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bitmap);
            let len = (side * side * 4) as usize;
            std::ptr::write_bytes(bits.cast::<u8>(), 0, len);
            if DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL) != 0 {
                GdiFlush();
                let mut rgba = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                // Classic XOR/AND icons have no alpha channel. Infer coverage from a
                // second draw on white, retaining opaque black pixels and transparency.
                if rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
                    std::ptr::write_bytes(bits.cast::<u8>(), 255, len);
                    DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL);
                    GdiFlush();
                    let white = std::slice::from_raw_parts(bits.cast::<u8>(), len);
                    for (pixel, over_white) in rgba
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(white.as_chunks::<4>().0)
                    {
                        pixel[3] = 255 - over_white[0].saturating_sub(pixel[0]);
                    }
                }
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                result = Some(ColorImage::from_rgba_premultiplied(
                    [side as usize; 2],
                    &rgba,
                ));
            }
            SelectObject(dc, old);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        DestroyIcon(icon);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_resource_has_enough_texels_for_the_actual_display_density() {
        let path = std::env::current_exe().unwrap();
        for ppp in [1., 1.5, 2., 3.5] {
            let side = icon_side(ppp);
            let image =
                extract(path.to_str().unwrap(), side).expect("test executable contains app.ico");
            assert!(image.size[0] as f32 >= 17. * ppp && image.pixels.iter().any(|p| p.a() > 0));
        }
    }
}
