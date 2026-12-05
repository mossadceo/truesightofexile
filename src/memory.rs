use std::{ffi::c_void, io, mem, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::{
            Debug::ReadProcessMemory,
            ToolHelp::{
                CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, TH32CS_SNAPMODULE,
            },
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ},
    },
    UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
};

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub fn game_window() -> Option<HWND> {
    let window = unsafe { FindWindowW(ptr::null(), wide("Path of Exile 2").as_ptr()) };
    (!window.is_null()).then_some(window)
}

pub fn window_pid(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

struct Handle(HANDLE);

// ReadProcessMemory and CloseHandle operate on a process-wide kernel handle.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Memory {
    process: Handle,
}

impl Memory {
    #[cfg(test)]
    pub(crate) fn current_process() -> Self {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        let handle = unsafe { OpenProcess(PROCESS_VM_READ, 0, GetCurrentProcessId()) };
        assert!(!handle.is_null());
        Self {
            process: Handle(handle),
        }
    }

    pub fn open(pid: u32) -> io::Result<(Self, usize, Vec<u8>)> {
        let handle =
            unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let memory = Self {
            process: Handle(handle),
        };

        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Handle(snapshot);
        let mut module: MODULEENTRY32W = unsafe { mem::zeroed() };
        module.dwSize = mem::size_of::<MODULEENTRY32W>() as u32;
        if unsafe { Module32FirstW(snapshot.0, &mut module) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let base = module.modBaseAddr as usize;
        let path = String::from_utf16_lossy(
            &module.szExePath[..module
                .szExePath
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(module.szExePath.len())],
        );
        Ok((memory, base, std::fs::read(path)?))
    }

    pub fn read(&self, address: usize, bytes: &mut [u8]) -> bool {
        if !pointer(address) || !address.checked_add(bytes.len()).is_some_and(pointer) {
            return false;
        }
        #[cfg(feature = "diagnostics")]
        crate::atlas_revealer::perf::record_read(bytes.len());
        let mut read = 0;
        let success = unsafe {
            ReadProcessMemory(
                self.process.0,
                address as *const c_void,
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                &mut read,
            )
        };
        success != 0 && read == bytes.len()
    }

    pub fn array<const N: usize>(&self, address: usize) -> Option<[u8; N]> {
        let mut data = [0; N];
        self.read(address, &mut data).then_some(data)
    }

    pub fn pointer(&self, address: usize) -> Option<usize> {
        let value = usize::from_le_bytes(self.array(address)?);
        pointer(value).then_some(value)
    }

    pub fn u32(&self, address: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.array(address)?))
    }

    pub fn vector(
        &self,
        address: usize,
        stride: usize,
        max_count: usize,
    ) -> Option<(usize, usize)> {
        let data = self.array::<24>(address)?;
        let first = word(&data, 0);
        let last = word(&data, 8);
        let capacity = word(&data, 16);
        let len = last.checked_sub(first)?;
        (pointer(first)
            && pointer(capacity)
            && last <= capacity
            && len.is_multiple_of(stride)
            && len / stride <= max_count)
            .then_some((first, len / stride))
    }

    pub fn utf16(&self, address: usize, count: usize) -> Option<String> {
        let mut bytes = vec![0; count * 2];
        if !self.read(address, &mut bytes) {
            return None;
        }
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .take_while(|&ch| ch != 0)
            .collect::<Vec<_>>();
        String::from_utf16(&units).ok()
    }

    pub fn wstring(&self, address: usize) -> Option<String> {
        let data = self.array::<32>(address)?;
        let count = word(&data, 16);
        let capacity = word(&data, 24);
        if count == 0 || count > 512 || capacity < count {
            return None;
        }
        let text = if capacity < 8 {
            address
        } else {
            word(&data, 0)
        };
        self.utf16(text, count)
    }
}

pub fn pointer(value: usize) -> bool {
    (0x10000..0x8000_0000_0000).contains(&value)
}

pub fn word(data: &[u8], offset: usize) -> usize {
    usize::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

pub fn dword(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}
