//! Small helpers for the Windows registry.
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY, *},
    },
};

pub fn get_number(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let (mut v, mut size) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some((&mut v as *mut u32).cast()), Some(&mut size))
    };
    (r == ERROR_SUCCESS).then_some(v)
}

pub fn get_text(root: HKEY, path: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

fn set(root: HKEY, path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> bool {
    unsafe {
        RegSetKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name), kind.0, Some(data.as_ptr().cast()), data.len() as u32) == ERROR_SUCCESS
    }
}

pub fn set_number(root: HKEY, path: &str, name: &str, v: u32) -> bool {
    set(root, path, name, REG_DWORD, &v.to_le_bytes())
}

pub fn set_text(root: HKEY, path: &str, name: &str, v: &str) -> bool {
    let data: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set(root, path, name, REG_SZ, &data)
}

pub fn delete(root: HKEY, path: &str, name: &str) -> bool {
    unsafe { RegDeleteKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name)) == ERROR_SUCCESS }
}

pub fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut key = HKEY::default();
    let mut all = Vec::new();
    unsafe {
        if RegOpenKeyExW(root, &HSTRING::from(path), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return all;
        }
        for i in 0.. {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(buf.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None) != ERROR_SUCCESS {
                break;
            }
            all.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    all
}
