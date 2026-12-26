use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING};

const PAGE: usize = 4096;
const BLOCK: usize = 65536;
const BYTES: usize = 32 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[repr(align(4096))]
struct Buffer([u8; BLOCK]);

pub(super) struct Disk {
    file: File,
    data: Box<Buffer>,
    expected: Box<Buffer>,
    random: bool,
    index: usize,
}
impl Disk {
    pub fn new(random: bool, stop: &AtomicBool) -> Result<Self, String> {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tm-disk-{}-{id}.tmp", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_NO_BUFFERING)
            .open(&path)
            .map_err(|e| {
                crate::i18n::fmt_tr(
                    "Создание временного файла {0}: {1}",
                    &[path.display().to_string(), e.to_string()],
                )
            })?;
        let mut disk = Self {
            file,
            random,
            index: 0,
            data: Box::new(Buffer([0; BLOCK])),
            expected: Box::new(Buffer([0; BLOCK])),
        };
        for page in disk.expected.0.chunks_exact_mut(PAGE) {
            let mut seed = 0x85ebca6bu32;
            for word in page.chunks_exact_mut(4) {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                word.copy_from_slice(&seed.to_le_bytes());
            }
        }
        for offset in (0..BYTES).step_by(BLOCK) {
            super::running(stop)?;
            disk.stamp(offset, BLOCK);
            disk.file
                .write_all(&disk.expected.0)
                .map_err(|e| crate::i18n::fmt_tr("Подготовка файла: {0}", &[e.to_string()]))?;
        }
        disk.file.sync_data().map_err(|e| {
            crate::i18n::fmt_tr("Сброс тестового файла на диск: {0}", &[e.to_string()])
        })?;
        Ok(disk)
    }
    fn stamp(&mut self, offset: usize, len: usize) {
        for (i, page) in self.expected.0[..len].chunks_exact_mut(PAGE).enumerate() {
            page[..8].copy_from_slice(&((offset / PAGE + i) as u64).to_le_bytes());
        }
    }
    pub fn batch(&mut self) -> Result<u64, String> {
        let len = if self.random { PAGE } else { BLOCK };
        let offset = self.index * len;
        self.file
            .seek(SeekFrom::Start(offset as u64))
            .and_then(|_| self.file.read_exact(&mut self.data.0[..len]))
            .map_err(|e| {
                crate::i18n::fmt_tr(
                    "Чтение временного файла по смещению {0}: {1}",
                    &[offset.to_string(), e.to_string()],
                )
            })?;
        self.stamp(offset, len);
        if self.data.0[..len] != self.expected.0[..len] {
            return Err(crate::i18n::fmt_tr(
                "Содержимое временного файла изменилось по смещению {0}.",
                &[offset.to_string()],
            ));
        }
        // A full-period permutation of the power-of-two page count, QD1.
        self.index = if self.random {
            self.index * 1664525 + 1013904223
        } else {
            self.index + 1
        } % (BYTES / len);
        Ok(if self.random { 1 } else { len as u64 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verified_reads_wrap_the_file_and_catch_changed_data() {
        let mut disk = Disk::new(false, &AtomicBool::new(false)).unwrap();
        disk.index = BYTES / BLOCK - 1;
        assert_eq!(disk.batch().unwrap(), BLOCK as u64);
        assert_eq!(disk.index, 0);
        disk.random = true;
        assert_eq!(disk.batch().unwrap(), 1);
        assert_ne!(disk.index, 0);
        disk.index = 0;
        disk.file.seek(SeekFrom::Start(0)).unwrap();
        disk.data.0.fill(0);
        disk.file.write_all(&disk.data.0[..PAGE]).unwrap();
        assert!(disk.batch().unwrap_err().contains("смещению 0"));
    }
}
