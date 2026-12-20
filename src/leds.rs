//! Physical Logitech wheel shift LED driver via Windows HID (`G27`, `G29`, `G923`, `G Pro`).

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HidD_GetAttributes, HidD_GetHidGuid,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, WriteFile,
};
use windows::core::PCWSTR;

const LOGITECH_VID: u16 = 0x046D;
const LED_PIDS: [u16; 7] = [0xC299, 0xC29B, 0xC24F, 0xC266, 0xC267, 0xC268, 0xC26E];

pub struct WheelLeds {
    handle: HANDLE,
    last_mask: AtomicU8,
}

impl WheelLeds {
    pub fn open() -> Option<Self> {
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
                if req_len < 8 || req_len > 2048 {
                    continue;
                }
                let mut buf = vec![0u32; (req_len as usize).div_ceil(4)];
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
                let Ok(probe) = CreateFileW(
                    PCWSTR(path_ptr),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                ) else {
                    continue;
                };
                if probe == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut attrs = HIDD_ATTRIBUTES {
                    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                let is_match = HidD_GetAttributes(probe, &mut attrs)
                    && attrs.VendorID == LOGITECH_VID
                    && LED_PIDS.contains(&attrs.ProductID);
                let _ = CloseHandle(probe);
                if is_match {
                    if let Ok(h) = CreateFileW(
                        PCWSTR(path_ptr),
                        FILE_GENERIC_WRITE.0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAGS_AND_ATTRIBUTES(0),
                        None,
                    ) {
                        if h != INVALID_HANDLE_VALUE {
                            crate::log_msg(&format!("leds: Logitech shift LEDs opened pid={:#06x}", attrs.ProductID));
                            found = Some(h);
                            break;
                        }
                    }
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(dev_info);

            found.map(|handle| Self {
                handle,
                last_mask: AtomicU8::new(0xFF),
            })
        }
    }

    pub fn update(&self, active: bool, rpm_frac: f32) {
        let mask = if !active || rpm_frac <= 0.45 {
            0x00
        } else if rpm_frac >= 0.88 {
            let ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            if (ms / 85) % 2 == 0 { 0x1F } else { 0x00 }
        } else {
            let step = ((rpm_frac - 0.45) / (0.88 - 0.45) * 5.0).ceil() as u32;
            match step.clamp(0, 5) {
                0 => 0x00,
                1 => 0x01,
                2 => 0x03,
                3 => 0x07,
                4 => 0x0F,
                _ => 0x1F,
            }
        };

        if self.last_mask.load(Relaxed) == mask {
            return;
        }
        let report = [0x00u8, 0xF8, 0x12, mask, 0x00, 0x00, 0x00];
        let mut written = 0u32;
        if unsafe { WriteFile(self.handle, Some(&report), Some(&mut written), None) }.is_ok() {
            self.last_mask.store(mask, Relaxed);
        }
    }
}

impl Drop for WheelLeds {
    fn drop(&mut self) {
        let report = [0x00u8, 0xF8, 0x12, 0x00, 0x00, 0x00, 0x00];
        let mut written = 0u32;
        unsafe {
            let _ = WriteFile(self.handle, Some(&report), Some(&mut written), None);
            let _ = CloseHandle(self.handle);
        }
    }
}
