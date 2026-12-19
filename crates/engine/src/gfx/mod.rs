// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.

// gpu start-up: picks a backend order per platform and falls through it until a device opens

mod arena;
mod blur;
mod geom;
mod pipelines;
mod pool;
mod progressive;
pub(crate) mod renderer;
mod scene;
mod schedule;
pub(crate) mod surface;

pub use blur::BlurQuality;
pub use geom::{Color, Rect};
pub use scene::{
    Backdrop, BackdropBlur, Edge, Fill, Glow, GlowMode, GlyphAt, GlyphLook, ImageId, Layer, Mask, Scene, Shadow,
};

// every offscreen picture is plain 8 bit, so layers blend in srgb space the way browsers do
pub(crate) const LAYER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

use std::sync::Arc;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

// optional gpu overrides read from launch flags or environment variables
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuPrefs {
    pub backends: Option<wgpu::Backends>,
    pub software: bool,
}

impl GpuPrefs {
    pub fn from_args(args: &[String]) -> Self {
        let backends = args
            .iter()
            .position(|a| a == "--backend")
            .and_then(|i| args.get(i + 1))
            .map(|s| wgpu::Backends::from_comma_list(s))
            .filter(|b| !b.is_empty());
        Self::with_env(args, std::env::var("SPOTIFRY_SOFTWARE").ok().as_deref(), backends)
    }

    fn with_env(args: &[String], env_software: Option<&str>, backends: Option<wgpu::Backends>) -> Self {
        let env_sw = env_software.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let software = env_sw || args.iter().any(|a| a == "--software");
        Self { backends, software }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GpuAttempt {
    backends: wgpu::Backends,
    power: wgpu::PowerPreference,
    fallback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Os {
    Windows,
    Linux,
    Mac,
}

impl Os {
    fn current() -> Self {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

// picks a safe backend order per platform, preferring dx12 on windows so buggy legacy intel vulkan drivers are never loaded;
// linux ends with the gl backend (egl, mesa llvmpipe when there is no gpu) so machines without vulkan still start
fn gpu_attempts(
    os: Os,
    requested: Option<wgpu::Backends>,
    env_power: Option<wgpu::PowerPreference>,
    force_software: bool,
) -> Vec<GpuAttempt> {
    let pref = env_power.unwrap_or(wgpu::PowerPreference::HighPerformance);
    let alt = match pref {
        wgpu::PowerPreference::LowPower => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::LowPower,
    };
    let none = wgpu::PowerPreference::None;
    if let Some(backends) = requested {
        if force_software {
            return vec![GpuAttempt {
                backends,
                power: none,
                fallback: true,
            }];
        }
        return vec![
            GpuAttempt {
                backends,
                power: pref,
                fallback: false,
            },
            GpuAttempt {
                backends,
                power: alt,
                fallback: false,
            },
            GpuAttempt {
                backends,
                power: none,
                fallback: true,
            },
        ];
    }
    match os {
        Os::Windows if force_software => vec![GpuAttempt {
            backends: wgpu::Backends::DX12,
            power: none,
            fallback: true,
        }],
        Os::Windows => vec![
            GpuAttempt {
                backends: wgpu::Backends::DX12,
                power: pref,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::DX12,
                power: alt,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::VULKAN,
                power: pref,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::DX12,
                power: none,
                fallback: true,
            },
        ],
        Os::Linux if force_software => vec![
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: none,
                fallback: true,
            },
            GpuAttempt {
                backends: wgpu::Backends::GL,
                power: none,
                fallback: false,
            },
        ],
        Os::Linux => vec![
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: pref,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: alt,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: none,
                fallback: true,
            },
            GpuAttempt {
                backends: wgpu::Backends::GL,
                power: none,
                fallback: false,
            },
        ],
        Os::Mac if force_software => vec![GpuAttempt {
            backends: wgpu::Backends::PRIMARY,
            power: none,
            fallback: true,
        }],
        Os::Mac => vec![
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: pref,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: alt,
                fallback: false,
            },
            GpuAttempt {
                backends: wgpu::Backends::PRIMARY,
                power: none,
                fallback: true,
            },
        ],
    }
}

// builds one isolated backend instance and defaults dx12 to windows builtin fxc so stray dxcompiler dlls on path never break startup
fn instance_for(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = backends;
    desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc.with_env();
    wgpu::Instance::new(desc)
}

fn device_for(
    adapter: &wgpu::Adapter,
    on_error: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("spotifry"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
    }))
    .map_err(|e| format!("Couldn't start the graphics card ({e})."))?;
    // a bad frame should log what went wrong, not take the whole app down
    device.on_uncaptured_error(Arc::new(move |e| on_error(format!("gpu error: {e}"))));
    Ok((device, queue))
}

impl Gpu {
    // opens a window surface and gpu together, falling through backends cleanly when a driver or virtual display adapter refuses
    pub fn open_window<W>(
        window: W,
        prefs: &GpuPrefs,
        log: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Result<(Self, wgpu::Surface<'static>), String>
    where
        W: Into<wgpu::SurfaceTarget<'static>> + Clone,
    {
        let requested = prefs
            .backends
            .or_else(|| wgpu::Backends::from_env().filter(|b| !b.is_empty()));
        let attempts = gpu_attempts(
            Os::current(),
            requested,
            wgpu::PowerPreference::from_env(),
            prefs.software,
        );
        let mut last_err = String::from("No compatible graphics adapter found.");
        for attempt in attempts {
            let instance = instance_for(attempt.backends);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = format!("Couldn't draw into the window ({e}).");
                    log(&format!(
                        "gpu try {:?} (fallback={}) surface failed: {e}",
                        attempt.backends, attempt.fallback
                    ));
                    continue;
                }
            };
            let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: attempt.power,
                force_fallback_adapter: attempt.fallback,
                compatible_surface: Some(&surface),
                apply_limit_buckets: false,
            })) {
                Ok(a) => a,
                Err(e) => {
                    last_err = format!("Couldn't find a graphics card to draw with ({e}).");
                    log(&format!(
                        "gpu try {:?} (fallback={}) adapter failed: {e}",
                        attempt.backends, attempt.fallback
                    ));
                    continue;
                }
            };
            if surface.get_capabilities(&adapter).formats.is_empty() {
                last_err = String::from("This graphics adapter has no supported window formats.");
                log(&format!(
                    "gpu try {:?} (fallback={}) had no surface formats",
                    attempt.backends, attempt.fallback
                ));
                continue;
            }
            let err_log = log.clone();
            match device_for(
                &adapter,
                Arc::new(move |msg| {
                    eprintln!("{msg}");
                    err_log(&msg);
                }),
            ) {
                Ok((device, queue)) => {
                    let info = adapter.get_info();
                    log(&format!(
                        "gpu ready: {} ({:?}, {:?}, fallback={})",
                        info.name, info.device_type, info.backend, attempt.fallback
                    ));
                    return Ok((
                        Self {
                            instance,
                            adapter,
                            device,
                            queue,
                        },
                        surface,
                    ));
                }
                Err(e) => {
                    last_err = e.clone();
                    log(&format!(
                        "gpu try {:?} (fallback={}) device failed: {e}",
                        attempt.backends, attempt.fallback
                    ));
                }
            }
        }
        Err(last_err)
    }

    // opens a gpu without a window for headless snapshots, benchmarks and audio checks
    pub fn open_headless(prefs: &GpuPrefs) -> Result<Self, String> {
        let requested = prefs
            .backends
            .or_else(|| wgpu::Backends::from_env().filter(|b| !b.is_empty()));
        let attempts = gpu_attempts(
            Os::current(),
            requested,
            wgpu::PowerPreference::from_env(),
            prefs.software,
        );
        let mut last_err = String::from("No compatible graphics adapter found.");
        for attempt in attempts {
            let instance = instance_for(attempt.backends);
            let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: attempt.power,
                force_fallback_adapter: attempt.fallback,
                compatible_surface: None,
                apply_limit_buckets: false,
            })) {
                Ok(a) => a,
                Err(e) => {
                    last_err = format!("Couldn't find a graphics card to draw with ({e}).");
                    continue;
                }
            };
            match device_for(&adapter, Arc::new(|msg| eprintln!("{msg}"))) {
                Ok((device, queue)) => {
                    return Ok(Self {
                        instance,
                        adapter,
                        device,
                        queue,
                    });
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;

    const PRIMARY: wgpu::Backends = wgpu::Backends::PRIMARY;

    #[test]
    fn windows_defaults_to_dx12_before_vulkan_and_warp_fallback() {
        let plan = gpu_attempts(Os::Windows, None, None, false);
        assert_eq!(plan.len(), 4);
        assert_eq!((plan[0].backends, plan[0].fallback), (wgpu::Backends::DX12, false));
        assert_eq!((plan[1].backends, plan[1].fallback), (wgpu::Backends::DX12, false));
        assert_ne!(plan[0].power, plan[1].power);
        assert_eq!((plan[2].backends, plan[2].fallback), (wgpu::Backends::VULKAN, false));
        assert_eq!((plan[3].backends, plan[3].fallback), (wgpu::Backends::DX12, true));
    }

    #[test]
    fn linux_tries_gl_after_vulkan_fallback() {
        let plan = gpu_attempts(Os::Linux, None, None, false);
        let high = wgpu::PowerPreference::HighPerformance;
        let low = wgpu::PowerPreference::LowPower;
        let none = wgpu::PowerPreference::None;
        assert_eq!(
            plan,
            vec![
                GpuAttempt {
                    backends: PRIMARY,
                    power: high,
                    fallback: false
                },
                GpuAttempt {
                    backends: PRIMARY,
                    power: low,
                    fallback: false
                },
                GpuAttempt {
                    backends: PRIMARY,
                    power: none,
                    fallback: true
                },
                GpuAttempt {
                    backends: wgpu::Backends::GL,
                    power: none,
                    fallback: false
                },
            ]
        );
    }

    #[test]
    fn mac_has_no_gl_attempt() {
        let plan = gpu_attempts(Os::Mac, None, None, false);
        assert_eq!(plan.len(), 3);
        assert!(plan.iter().all(|a| !a.backends.contains(wgpu::Backends::GL)));
    }

    #[test]
    fn software_flag_and_env_force_fallback() {
        let none = wgpu::PowerPreference::None;
        let linux = gpu_attempts(Os::Linux, None, None, true);
        assert_eq!(
            linux,
            vec![
                GpuAttempt {
                    backends: PRIMARY,
                    power: none,
                    fallback: true
                },
                GpuAttempt {
                    backends: wgpu::Backends::GL,
                    power: none,
                    fallback: false
                },
            ]
        );
        let win = gpu_attempts(Os::Windows, None, None, true);
        assert_eq!(
            win,
            vec![GpuAttempt {
                backends: wgpu::Backends::DX12,
                power: none,
                fallback: true
            }]
        );

        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(GpuPrefs::from_args(&args(&["--software"])).software);
        assert!(GpuPrefs::with_env(&[], Some("1"), None).software);
        assert!(!GpuPrefs::with_env(&[], Some("0"), None).software);
        assert_eq!(
            GpuPrefs::from_args(&args(&["--backend", "vulkan"])).backends,
            Some(wgpu::Backends::VULKAN)
        );
    }

    #[test]
    fn theme_defaults_match_master() {
        let t = Theme::default();
        assert_eq!(t.bg, Color::hex(0x08090B));
        assert_eq!(t.ink, Color::hex(0xF2F3F5));
        assert_eq!(t.pop, Color::hex(0x17191E));
        assert_eq!(t.on_ink, Color::hex(0x0C0D10));
        assert_eq!(t.accent, Color::hex(0xFF8A3D));
        assert_eq!(t.on_accent, Color::hex(0x2A1205));
        assert_eq!(t.danger, Color::hex(0xFF6A55));
        assert_eq!(t.on_danger, Color::hex(0x2A0905));
        assert_eq!(t.ink(0.5).a, 0.5);
    }

    #[test]
    fn color_rgba8_round_trips() {
        assert_eq!(Color::rgba8(255, 138, 61, 1.0).to_rgb8(), [255, 138, 61]);
    }

    #[test]
    fn all_builtin_wgsl_shaders_validate_with_downlevel_capabilities() {
        let wgsl_sources = [
            ("quad", include_str!("shaders/quad.wgsl")),
            ("blur", include_str!("shaders/blur.wgsl")),
            ("progressive", include_str!("shaders/progressive.wgsl")),
            ("composite", include_str!("shaders/composite.wgsl")),
        ];
        for (name, src) in wgsl_sources {
            let module = wgpu::naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name} parse: {}", e.emit_to_string(src)));
            let info = wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name} validate: {e}"));
            #[cfg(target_os = "windows")]
            {
                let mut out = String::new();
                let opts = wgpu::naga::back::hlsl::Options {
                    shader_model: wgpu::naga::back::hlsl::ShaderModel::V5_1,
                    ..Default::default()
                };
                let pipeline_opts = Default::default();
                let mut w = wgpu::naga::back::hlsl::Writer::new(&mut out, &opts, &pipeline_opts);
                w.write(&module, &info, None)
                    .unwrap_or_else(|e| panic!("{name} hlsl 5.1: {e}"));
            }
            let _ = info;
        }
    }
}
