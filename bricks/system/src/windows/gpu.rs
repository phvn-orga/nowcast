//! Graphics cards: the display adapters SetupAPI lists, NVIDIA's only,
//! measured by `nvidia-smi`. The other cards are absent: their source on
//! Windows has not been verified on a machine that has one.

use std::collections::HashMap;
use std::ptr;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA,
    SPDRP_ADDRESS, SPDRP_BUSNUMBER, SPDRP_DEVICEDESC, SPDRP_HARDWAREID,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceRegistryPropertyW,
};
use windows_sys::Win32::Foundation::{FALSE, INVALID_HANDLE_VALUE};

use crate::nvidia::NvidiaReading;
use crate::sources::{Gpu, Vendor};

const NVIDIA: u16 = 0x10de;

/// An NVIDIA card.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The PCI address, in sysfs's form: `0000:01:00.0`.
    pub id: String,
    /// The device's description, as its driver names it.
    pub name: Option<String>,
}

/// The NVIDIA cards present, by address.
pub fn cards() -> Vec<Card> {
    let Some(adapters) = Adapters::present() else {
        return Vec::new();
    };
    let mut cards = Vec::new();
    for index in 0.. {
        let mut device = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: the list is open and `device` has its size set.
        if unsafe { SetupDiEnumDeviceInfo(adapters.0, index, &mut device) } == FALSE {
            break;
        }
        let hardware = adapters.text(&device, SPDRP_HARDWAREID);
        if hardware.as_deref().and_then(vendor) != Some(NVIDIA) {
            continue;
        }
        let (Some(bus), Some(address)) = (
            adapters.number(&device, SPDRP_BUSNUMBER),
            adapters.number(&device, SPDRP_ADDRESS),
        ) else {
            continue;
        };
        cards.push(Card {
            id: pci_address(bus, address),
            name: adapters.text(&device, SPDRP_DEVICEDESC),
        });
    }
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    cards.dedup_by(|a, b| a.id == b.id);
    cards
}

/// What `card` gives, with what `nvidia-smi` said of it.
pub fn reading(card: &Card, nvidia: Option<&HashMap<String, NvidiaReading>>) -> Gpu {
    let nvidia = nvidia.and_then(|n| n.get(&card.id));
    Gpu {
        id: card.id.clone(),
        vendor: Vendor::Nvidia,
        name: card
            .name
            .clone()
            .or_else(|| nvidia.and_then(|n| n.name.clone())),
        suspended: false,
        usage: nvidia.and_then(|n| n.usage),
        temp_c: nvidia.and_then(|n| n.temp_c),
        vram_used_mib: nvidia.and_then(|n| n.vram_used_mib),
        vram_total_mib: nvidia.and_then(|n| n.vram_total_mib),
        gtt_used_mib: None,
        gtt_total_mib: None,
    }
}

/// The vendor of a PCI hardware id: `PCI\VEN_10DE&DEV_2705&...`.
fn vendor(hardware_id: &str) -> Option<u16> {
    let rest = hardware_id.strip_prefix(r"PCI\VEN_")?;
    u16::from_str_radix(rest.get(..4)?, 16).ok()
}

/// The PCI address of a device on `bus`, whose `address` holds the device
/// number in its high word and the function in its low word. Windows gives
/// no domain: it is the first.
fn pci_address(bus: u32, address: u32) -> String {
    format!(
        "0000:{bus:02x}:{:02x}.{:x}",
        address >> 16,
        address & 0xffff
    )
}

/// The display adapters present, listed by SetupAPI.
struct Adapters(HDEVINFO);

impl Adapters {
    fn present() -> Option<Self> {
        // SAFETY: the class GUID outlives the call; no other pointer.
        let list = unsafe {
            SetupDiGetClassDevsW(
                &GUID_DEVCLASS_DISPLAY,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT,
            )
        };
        (list != INVALID_HANDLE_VALUE as HDEVINFO).then_some(Self(list))
    }

    /// The raw value of a device's `property`.
    fn property(
        &self,
        device: &SP_DEVINFO_DATA,
        property: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<Vec<u8>> {
        let mut size = 0;
        // SAFETY: a null buffer of size 0 asks for the size the value needs.
        unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                property,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &mut size,
            )
        };
        if size == 0 {
            return None;
        }
        let mut value = vec![0u8; size as usize];
        // SAFETY: `value` holds `size` bytes.
        let read = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                property,
                ptr::null_mut(),
                value.as_mut_ptr(),
                size,
                ptr::null_mut(),
            )
        };
        (read != FALSE).then_some(value)
    }

    /// A text property, the first string of a list of strings.
    fn text(
        &self,
        device: &SP_DEVINFO_DATA,
        property: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<String> {
        let value = self.property(device, property)?;
        let units: Vec<u16> = value
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16(&units)
            .ok()
            .filter(|text| !text.is_empty())
    }

    /// A number property.
    fn number(
        &self,
        device: &SP_DEVINFO_DATA,
        property: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<u32> {
        let value = self.property(device, property)?;
        Some(u32::from_le_bytes(value.get(..4)?.try_into().ok()?))
    }
}

impl Drop for Adapters {
    fn drop(&mut self) {
        // SAFETY: the list is open.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::nvidia::parse_nvidia_smi;
    use crate::sample::gpu_entry;

    #[test]
    fn the_vendor_comes_from_the_hardware_id() {
        assert_eq!(
            vendor(r"PCI\VEN_10DE&DEV_2705&SUBSYS_413E1458&REV_A1"),
            Some(NVIDIA)
        );
        assert_eq!(vendor(r"PCI\VEN_1002&DEV_150E"), Some(0x1002));
        assert_eq!(vendor(r"ROOT\DISPLAY"), None);
        assert_eq!(vendor(r"PCI\VEN_"), None);
    }

    #[test]
    fn the_address_matches_nvidia_smi_s() {
        assert_eq!(pci_address(1, 0), "0000:01:00.0");
        assert_eq!(pci_address(0x65, (0x1f << 16) | 3), "0000:65:1f.3");
    }

    #[test]
    fn a_card_takes_nvidia_smi_s_measures() {
        let card = Card {
            id: "0000:01:00.0".into(),
            name: None,
        };
        assert_eq!(
            gpu_entry(&reading(&card, None)),
            json!({ "id": "0000:01:00.0", "vendor": "nvidia" })
        );
        let readings = parse_nvidia_smi("00000000:01:00.0, RTX, 5, 10, 20, 30\n");
        assert_eq!(
            gpu_entry(&reading(&card, Some(&readings))),
            json!({
                "id": "0000:01:00.0", "vendor": "nvidia", "name": "RTX",
                "usage": 5, "temp_c": 30, "vram_used_mib": 10, "vram_total_mib": 20
            })
        );
        let named = Card {
            name: Some("NVIDIA GeForce RTX 4070".into()),
            ..card
        };
        assert_eq!(
            gpu_entry(&reading(&named, Some(&readings)))["name"],
            "NVIDIA GeForce RTX 4070"
        );
    }

    #[test]
    fn the_cards_list_on_this_machine() {
        // Every NVIDIA card has an address and a name; the machine may
        // have none.
        for card in cards() {
            println!("{card:?}");
            assert_eq!(card.id.len(), "0000:01:00.0".len(), "{card:?}");
            assert!(card.name.is_some(), "{card:?}");
        }
    }
}
