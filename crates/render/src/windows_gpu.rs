//! DX12 compiler selection for the window and the native cook worker.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Select an installed SDK compiler for automatic DX12 setup, preserving the rest of the caller's descriptor.
pub fn configure_windows_dxc(descriptor: &mut wgpu::InstanceDescriptor) -> bool {
    if !descriptor.backends.contains(wgpu::Backends::DX12) || !matches!(descriptor.backend_options.dx12.shader_compiler, wgpu::Dx12Compiler::Auto) {
        return false;
    }

    static COMPILER: OnceLock<Option<String>> = OnceLock::new();
    let Some(path) = COMPILER.get_or_init(sdk_compiler) else { return false };
    descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc { dxc_path: path.clone() };
    true
}

fn sdk_compiler() -> Option<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => return None,
    };
    let installed = |bin: &Path| {
        let path = bin.join(arch).join("dxcompiler.dll");
        let path = path.to_str()?;
        let info = winsafe::HVERSIONINFO::GetFileVersionInfo(path).ok()?;
        let version = info.version_info().ok()?.dwFileVersion();

        // wgpu 30 requires DXC 1.8.2502 or later; an SDK directory can survive several compiler updates
        (version >= [1, 8, 2502, 0]).then(|| (version, path.to_owned()))
    };
    let directory = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|path| path.is_absolute());
    if let Some((_, path)) = directory("WindowsSdkVerBinPath").and_then(|bin| installed(&bin)) {
        return Some(path);
    }

    let mut roots: Vec<_> = [
        directory("WindowsSdkBinPath"),
        directory("WindowsSdkDir").map(|root| root.join("bin")),
        directory("ProgramFiles(x86)").map(|root| root.join("Windows Kits/10/bin")),
        directory("ProgramFiles").map(|root| root.join("Windows Kits/10/bin")),
    ]
    .into_iter()
    .flatten()
    .collect();
    roots.sort();
    roots.dedup();
    let mut newest = None;
    for bin in roots {
        let Ok(entries) = bin.read_dir() else { continue };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(|name| name.split('.').all(|part| part.parse::<u32>().is_ok())) {
                newest = newest.max(installed(&entry.path()));
            }
        }
    }
    newest.map(|(_, path)| path)
}

pub(crate) fn native_gpu_instance() -> Result<wgpu::Instance, craft_gpu_device::OpenError> {
    let mut descriptor = craft_gpu_device::native_descriptor();
    let supported = (wgpu::Backends::VULKAN | wgpu::Backends::DX12) & wgpu::Instance::enabled_backend_features();
    let admitted = wgpu::Backends::from_env().unwrap_or(supported) & supported;
    if admitted.is_empty() {
        return Err(craft_gpu_device::OpenError::NoAdapter);
    }

    let restricted = admitted != supported;
    if restricted {
        descriptor.backends = admitted;
    }
    if !configure_windows_dxc(&mut descriptor) && !restricted {
        return craft_gpu_device::native_instance();
    }

    // Only custom backend or compiler descriptors need an instance outside the suite's shared default
    static VULKAN: OnceLock<wgpu::Instance> = OnceLock::new();
    static DX12: OnceLock<wgpu::Instance> = OnceLock::new();
    static ALL: OnceLock<wgpu::Instance> = OnceLock::new();
    let instance = match admitted {
        wgpu::Backends::VULKAN => &VULKAN,
        wgpu::Backends::DX12 => &DX12,
        _ => &ALL,
    };
    Ok(instance.get_or_init(|| wgpu::Instance::new(descriptor)).clone())
}
