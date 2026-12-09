//! Positioned reads and writes, so pieces of one file can be read and written from
//! several threads at once without seeking.

use std::{fs::File, io::IoSlice};

#[cfg(unix)]
pub fn read_exact_at(f: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, offset)
}

#[cfg(unix)]
pub fn write_all_at(f: &File, offset: u64, buf: &[u8]) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, offset)
}

#[cfg(windows)]
pub fn read_exact_at(f: &File, mut offset: u64, mut buf: &mut [u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_read(buf, offset)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

#[cfg(windows)]
pub fn write_all_at(f: &File, mut offset: u64, mut buf: &[u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, offset)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        offset += n as u64;
        buf = &buf[n..];
    }
    Ok(())
}

/// Writes a block that arrived in two parts (the end and the start of a peer's ring
/// buffer). Two positioned writes; blocks are 16 KiB, so a second call costs little
/// and works the same on every platform and offset.
pub fn write_two_at(f: &File, offset: u64, bufs: [IoSlice<'_>; 2]) -> std::io::Result<usize> {
    write_all_at(f, offset, &bufs[0])?;
    write_all_at(f, offset + bufs[0].len() as u64, &bufs[1])?;
    Ok(bufs[0].len() + bufs[1].len())
}

/// Windows: mark a file sparse, so the parts not written yet take no disk space.
#[cfg(windows)]
pub fn mark_sparse(f: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{System::IO::DeviceIoControl, System::Ioctl::FSCTL_SET_SPARSE};
    let mut returned = 0u32;
    // SAFETY: a valid handle owned by `f`; no input or output buffers.
    unsafe {
        DeviceIoControl(
            f.as_raw_handle() as _,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        ) != 0
    }
}

#[cfg(test)]
mod tests {
    use std::io::{IoSlice, Read, Seek};

    use super::write_two_at;

    #[test]
    fn a_block_in_two_parts_lands_in_one_piece() {
        let td = tempfile::TempDir::with_prefix("membrane_two").unwrap();
        let data: Vec<u8> = (0..16384u32).map(|i| (i * 7 % 251) as u8).collect();
        for split in [0, 1000, 16384] {
            for offset in [0u64, 12345] {
                let path = td.path().join(format!("Mirelle_{split}_{offset}.bin"));
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .read(true)
                    .write(true)
                    .open(&path)
                    .unwrap();
                let (a, b) = data.split_at(split);
                assert_eq!(
                    write_two_at(&f, offset, [IoSlice::new(a), IoSlice::new(b)]).unwrap(),
                    data.len()
                );
                let mut f = std::fs::File::open(&path).unwrap();
                assert_eq!(f.metadata().unwrap().len(), offset + data.len() as u64);
                f.seek(std::io::SeekFrom::Start(offset)).unwrap();
                let mut back = vec![0; data.len()];
                f.read_exact(&mut back).unwrap();
                assert_eq!(back, data, "split {split} at {offset}");
            }
        }
    }
}
