//! Opening files and walking folders, with Python's error messages.

use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::text;

/// Token positions are 32-bit numbers. Leaves room for a few bytes that rules
/// put around a value to scan it again.
const MAX_SIZE: usize = u32::MAX as usize - 16;

pub fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    std::ffi::OsString::from_vec(bytes).into()
}

pub fn read(path: &Path) -> Result<Vec<u8>, Vec<u8>> {
    let read = || {
        let mut file = fs::File::open(path)?;
        let mut data = Vec::new();
        if !read_at_once(&mut file, &mut data)? {
            file.read_to_end(&mut data)?;
        }
        check_size(data)
    };
    read().map_err(|e| error_message(&e, Some(path)))
}

/// Tries to read a regular file with one call. If that gives as many bytes as the
/// system said, there is no need for another one to find the end. Returns false if
/// there may be more to read.
fn read_at_once(file: &mut fs::File, data: &mut Vec<u8>) -> io::Result<bool> {
    let size = match file.metadata() {
        Ok(metadata) if metadata.is_file() => metadata.len(),
        _ => 0,
    };
    let Some(size) = usize::try_from(size)
        .ok()
        .filter(|size| (1..=MAX_SIZE).contains(size))
    else {
        return Ok(false);
    };
    // One more byte shows whether the file is longer. It is also the place for the NUL.
    *data = vec![0; size + 1];
    let count = match file.read(data) {
        Err(e) if e.kind() == io::ErrorKind::Interrupted => 0,
        result => result?,
    };
    data.truncate(count);
    Ok(count == size)
}

/// For files that are ignored, but still have to exist.
pub fn check_readable(path: &Path) -> Result<(), Vec<u8>> {
    let result = fs::File::open(path);
    result
        .map(|_| ())
        .map_err(|e| error_message(&e, Some(path)))
}

pub fn read_stdin() -> Result<Vec<u8>, Vec<u8>> {
    let mut data = Vec::new();
    let result = io::stdin().lock().read_to_end(&mut data);
    let result = result.and_then(|_| check_size(data));
    result.map_err(|e| error_message(&e, None))
}

fn check_size(data: Vec<u8>) -> io::Result<Vec<u8>> {
    // UTF-16 can become half as long again in UTF-8.
    if data.len() / 2 > MAX_SIZE / 3 {
        return Err(io::Error::from_raw_os_error(EFBIG));
    }
    Ok(data)
}

const EFBIG: i32 = 27;

/// `[Errno 2] No such file or directory: 'path'`
pub fn error_message(error: &io::Error, path: Option<&Path>) -> Vec<u8> {
    let code = error.raw_os_error().unwrap_or(0);
    let text = error.to_string();
    let text = text.strip_suffix(&format!(" (os error {code})"));
    let text = text.map_or_else(|| error.to_string(), str::to_string);
    let mut message = format!("[Errno {code}] {text}").into_bytes();
    if let Some(path) = path {
        message.extend(b": ");
        message.extend(text::repr(&text::from_os(path.as_os_str().as_bytes())));
    }
    message
}

/// Calls `found` for all files in a folder, in the order of Python's `os.walk`:
/// first the files of a folder, then its subfolders, each in the order in which
/// the system lists them. Links to folders aren't followed. Folders that can't
/// be read are skipped.
pub fn walk(folder: PathBuf, found: &mut impl FnMut(PathBuf)) {
    let mut folders = vec![folder];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut subfolders = Vec::new();
        let mut files = Vec::new();
        let mut is_complete = true;
        for entry in entries {
            let Ok(entry) = entry else {
                is_complete = false;
                break;
            };
            let path = entry.path();
            let kind = entry.file_type();
            let is_link = kind.as_ref().is_ok_and(fs::FileType::is_symlink);
            if is_link && path.is_dir() {
                continue;
            }
            if kind.is_ok_and(|kind| kind.is_dir()) {
                subfolders.push(path);
            } else {
                files.push(path);
            }
        }
        if is_complete {
            files.into_iter().for_each(&mut *found);
            folders.extend(subfolders.into_iter().rev());
        }
    }
}
