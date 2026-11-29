use super::system_library;
use ash::{Entry, StaticFn, vk};
use std::collections::BTreeMap;

pub(super) fn versions() -> BTreeMap<u64, Option<String>> {
    let mut versions = BTreeMap::new();
    let Some(lib) = system_library("vulkan-1.dll") else {
        return versions;
    };
    unsafe {
        let Ok(get) = lib.get(b"vkGetInstanceProcAddr") else {
            return versions;
        };
        let entry = Entry::from_static_fn(StaticFn {
            get_instance_proc_addr: *get,
        });
        if entry
            .try_enumerate_instance_version()
            .ok()
            .flatten()
            .unwrap_or(0)
            < vk::API_VERSION_1_1
        {
            return versions;
        }
        let app = vk::ApplicationInfo::default()
            .application_name(c"TM")
            .api_version(vk::API_VERSION_1_1);
        let Ok(instance) = entry.create_instance(
            &vk::InstanceCreateInfo::default().application_info(&app),
            None,
        ) else {
            return versions;
        };
        for gpu in instance.enumerate_physical_devices().unwrap_or_default() {
            if instance.get_physical_device_properties(gpu).api_version < vk::API_VERSION_1_1 {
                continue;
            }
            let mut id = vk::PhysicalDeviceIDProperties::default();
            let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
            instance.get_physical_device_properties2(gpu, &mut props);
            let v = props.properties.api_version;
            if id.device_luid_valid == vk::TRUE && id.device_luid != [0; 8] {
                let version = format!(
                    "{}.{}.{}",
                    vk::api_version_major(v),
                    vk::api_version_minor(v),
                    vk::api_version_patch(v)
                );
                versions
                    .entry(u64::from_le_bytes(id.device_luid))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(version));
            }
        }
        instance.destroy_instance(None);
    }
    versions
}
