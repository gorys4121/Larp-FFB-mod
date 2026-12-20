//! Physical wheel RPM shift LEDs for Logitech (`G27`, `G29`, `G923`, `G Pro` via HID)
//! and MOZA (`R3`, `R5`, `R9`, `R12`, `R16`, `R21` via USB serial COM port).
//! Logitech protocol from Linux `hid-lg4ff.c` / `new-lg4ff` (GPL-2.0).
//! MOZA protocol credited to `maruyamajin/wheel-bridge` (GPL-3.0-or-later, crediting
//! Monocoque & Boxflat) and `kipavy/gta6-wheel` (GPL-3.0-or-later).

use std::sync::atomic::{AtomicU16, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Devices::Communication::{
    COMMTIMEOUTS, DCB, GetCommState, SetCommState, SetCommTimeouts,
};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HidD_GetAttributes, HidD_GetHidGuid,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, WriteFile,
};
use windows::core::{GUID, PCWSTR};

const LOGITECH_VID: u16 = 0x046D;
const LOGITECH_PIDS: [u16; 6] = [0xC29B, 0xC24F, 0xC266, 0xC267, 0xC268, 0xC26E];
const MOZA_VID: u16 = 0x346E;
const MOZA_PIDS: [u16; 10] = [
    0x0000, 0x0010, // R16/R21
    0x0002, 0x0012, // R9
    0x0004, 0x0014, // R5
    0x0005, 0x0015, // R3
    0x0006, 0x0016, // R12
];
const COM_PORT_GUID: GUID = GUID::from_u128(0x86E0D1E0_8089_11D0_9CE4_08003E301F73);

#[derive(Clone, Copy, PartialEq, Eq)]
enum LedProto {
    Logitech,
    Moza,
}

pub struct WheelLeds {
    handle: HANDLE,
    proto: LedProto,
    last_mask: AtomicU16,
}

fn hex_after(s: &str, tag: &str) -> Option<u16> {
    let i = s.find(tag)? + tag.len();
    let d = s.get(i..i + 4)?;
    if !d.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(d, 16).ok()
}

fn moza_checksum(mut m: [u8; 11]) -> [u8; 11] {
    let mut sum: u8 = 0x0D;
    for b in &m[..10] {
        sum = sum.wrapping_add(*b);
    }
    m[10] = sum;
    m
}

impl WheelLeds {
    pub fn open() -> Option<Self> {
        Self::open_logitech().or_else(Self::open_moza)
    }

    fn open_logitech() -> Option<Self> {
        unsafe {
            let guid = HidD_GetHidGuid();
            let dev_info = SetupDiGetClassDevsW(
                Some(&guid),
                None,
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .ok()?;

            let mut found = None;
            let mut idx = 0u32;
            loop {
                let mut if_data = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDeviceInterfaces(dev_info, None, &guid, idx, &mut if_data).is_err() {
                    break;
                }
                idx += 1;

                let mut req_len = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    None,
                    0,
                    Some(&mut req_len),
                    None,
                );
                if !(8..=2048).contains(&req_len) {
                    continue;
                }
                let mut buf = vec![0u8; req_len as usize];
                let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    Some(detail),
                    req_len,
                    None,
                    None,
                )
                .is_err()
                {
                    continue;
                }
                let path_ptr = (*detail).DevicePath.as_ptr();
                let Ok(h) = CreateFileW(
                    PCWSTR(path_ptr),
                    FILE_GENERIC_WRITE.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                ) else {
                    continue;
                };
                if h == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut attrs = HIDD_ATTRIBUTES {
                    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                if HidD_GetAttributes(h, &mut attrs)
                    && attrs.VendorID == LOGITECH_VID
                    && LOGITECH_PIDS.contains(&attrs.ProductID)
                {
                    crate::log_msg(&format!(
                        "leds: Logitech shift LEDs opened pid={:#06x}",
                        attrs.ProductID
                    ));
                    found = Some(h);
                    break;
                }
                let _ = CloseHandle(h);
            }
            let _ = SetupDiDestroyDeviceInfoList(dev_info);

            found.map(|handle| Self {
                handle,
                proto: LedProto::Logitech,
                last_mask: AtomicU16::new(u16::MAX),
            })
        }
    }

    fn open_moza() -> Option<Self> {
        unsafe {
            let dev_info = SetupDiGetClassDevsW(
                Some(&COM_PORT_GUID),
                None,
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .ok()?;

            let mut found = None;
            let mut idx = 0u32;
            loop {
                let mut if_data = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDeviceInterfaces(
                    dev_info,
                    None,
                    &COM_PORT_GUID,
                    idx,
                    &mut if_data,
                )
                .is_err()
                {
                    break;
                }
                idx += 1;

                let mut req_len = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    None,
                    0,
                    Some(&mut req_len),
                    None,
                );
                if !(8..=2048).contains(&req_len) {
                    continue;
                }
                let mut buf = vec![0u8; req_len as usize];
                let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    Some(detail),
                    req_len,
                    None,
                    None,
                )
                .is_err()
                {
                    continue;
                }
                let path_ptr = (*detail).DevicePath.as_ptr();
                let mut len = 0usize;
                while *path_ptr.add(len) != 0 && len < 512 {
                    len += 1;
                }
                let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len))
                    .to_ascii_lowercase();
                let (Some(vid), Some(pid)) = (hex_after(&path, "vid_"), hex_after(&path, "pid_"))
                else {
                    continue;
                };
                if vid != MOZA_VID || !MOZA_PIDS.contains(&pid) {
                    continue;
                }
                let Ok(h) = CreateFileW(
                    PCWSTR(path_ptr),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    Default::default(),
                    None,
                ) else {
                    continue;
                };
                if h == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut dcb = DCB {
                    DCBlength: std::mem::size_of::<DCB>() as u32,
                    ..Default::default()
                };
                if GetCommState(h, &mut dcb).is_ok() {
                    dcb.BaudRate = 115_200;
                    dcb.ByteSize = 8;
                    dcb.Parity = windows::Win32::Devices::Communication::NOPARITY;
                    dcb.StopBits = windows::Win32::Devices::Communication::ONESTOPBIT;
                    let _ = SetCommState(h, &dcb);
                }
                let timeouts = COMMTIMEOUTS {
                    ReadIntervalTimeout: 50,
                    ReadTotalTimeoutConstant: 50,
                    WriteTotalTimeoutConstant: 50,
                    ..Default::default()
                };
                let _ = SetCommTimeouts(h, &timeouts);
                crate::log_msg(&format!("leds: MOZA shift LEDs opened pid={pid:#06x}"));
                found = Some(h);
                break;
            }
            let _ = SetupDiDestroyDeviceInfoList(dev_info);

            found.map(|handle| Self {
                handle,
                proto: LedProto::Moza,
                last_mask: AtomicU16::new(u16::MAX),
            })
        }
    }

    fn send_mask(&self, mask: u16) {
        let mut written = 0u32;
        unsafe {
            match self.proto {
                LedProto::Logitech => {
                    let report = [0x00u8, 0xF8, 0x12, (mask & 0x1F) as u8, 0x00, 0x00, 0x00, 0x00];
                    let _ = WriteFile(self.handle, Some(&report), Some(&mut written), None);
                }
                LedProto::Moza => {
                    let lo = (mask & 0xFF) as u8;
                    let hi = ((mask >> 8) & 0x03) as u8;
                    let m1 = moza_checksum([0x7E, 0x06, 0x41, 0x13, 0xFD, 0xDE, 0, 0, hi, lo, 0]);
                    let m2 = moza_checksum([0x7E, 0x06, 0x3F, 0x17, 0x1A, 0, lo, hi, 0, 0, 0]);
                    let _ = WriteFile(self.handle, Some(&m1), Some(&mut written), None);
                    let _ = WriteFile(self.handle, Some(&m2), Some(&mut written), None);
                }
            }
        }
    }

    pub fn update(&self, active: bool, rpm_frac: f32) {
        let count: u32 = match self.proto {
            LedProto::Logitech => 5,
            LedProto::Moza => 10,
        };
        let mask = if !active || rpm_frac <= 0.48 {
            0x0000
        } else if rpm_frac >= 0.88 {
            let ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            if (ms / 85) % 2 == 0 {
                (1u16 << count) - 1
            } else {
                0x0000
            }
        } else {
            let lit = (((rpm_frac - 0.48) / (0.88 - 0.48) * count as f32).ceil() as u32)
                .clamp(0, count);
            if lit == 0 { 0 } else { (1u16 << lit) - 1 }
        };

        if self.last_mask.swap(mask, Relaxed) == mask {
            return;
        }
        self.send_mask(mask);
    }
}

impl Drop for WheelLeds {
    fn drop(&mut self) {
        self.send_mask(0);
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}
