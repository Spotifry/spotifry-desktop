// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// how the window surface is set up: its pixel format, colour space and how it blends with the desktop

// the window loop (05.8) is what calls these, until then only the tests do
#![allow(dead_code)]

// prefers 8 bit sdr formats before float targets so hyprland never reads srgb ui as linear scrgb
pub(crate) fn pick_surface_format(caps: &wgpu::SurfaceCapabilities) -> Option<wgpu::TextureFormat> {
    const PREFERRED: &[wgpu::TextureFormat] = &[
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Rgb10a2Unorm,
    ];
    for &fmt in PREFERRED {
        if caps.formats.contains(&fmt) && caps.color_spaces(fmt).contains(wgpu::SurfaceColorSpaces::SRGB) {
            return Some(fmt);
        }
    }
    for &fmt in PREFERRED {
        if caps.formats.contains(&fmt) {
            return Some(fmt);
        }
    }
    caps.formats
        .iter()
        .copied()
        .find(|f| !f.is_srgb() && *f != wgpu::TextureFormat::Rgba16Float)
        .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
        .or_else(|| caps.formats.first().copied())
}

// locks the swapchain to plain srgb when supported so wayland color management never washes dark ui out
pub(crate) fn pick_color_space(
    caps: &wgpu::SurfaceCapabilities,
    format: wgpu::TextureFormat,
) -> wgpu::SurfaceColorSpace {
    if caps.color_spaces(format).contains(wgpu::SurfaceColorSpaces::SRGB) {
        wgpu::SurfaceColorSpace::Srgb
    } else {
        wgpu::SurfaceColorSpace::Auto
    }
}

// prefers opaque compositing so wayland compositors never alpha blend or blur behind the window
pub(crate) fn pick_alpha_mode(caps: &wgpu::SurfaceCapabilities) -> wgpu::CompositeAlphaMode {
    [wgpu::CompositeAlphaMode::Opaque, wgpu::CompositeAlphaMode::Inherit]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))
        .or_else(|| caps.alpha_modes.first().copied())
        .unwrap_or(wgpu::CompositeAlphaMode::Auto)
}

pub(crate) fn pick_see_through_mode(caps: &wgpu::SurfaceCapabilities) -> Option<wgpu::CompositeAlphaMode> {
    [
        wgpu::CompositeAlphaMode::PreMultiplied,
        wgpu::CompositeAlphaMode::PostMultiplied,
    ]
    .into_iter()
    .find(|m| caps.alpha_modes.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::renderer::present_needs_linear;

    #[test]
    fn skips_float_hdr_and_picks_opaque_srgb_on_wayland() {
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![
                wgpu::TextureFormat::Bgra8UnormSrgb,
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureFormat::Bgra8Unorm,
            ],
            format_capabilities: vec![
                wgpu::SurfaceFormatCapabilities {
                    format: wgpu::TextureFormat::Bgra8UnormSrgb,
                    color_spaces: wgpu::SurfaceColorSpaces::SRGB,
                },
                wgpu::SurfaceFormatCapabilities {
                    format: wgpu::TextureFormat::Rgba16Float,
                    color_spaces: wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR,
                },
                wgpu::SurfaceFormatCapabilities {
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    color_spaces: wgpu::SurfaceColorSpaces::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![
                wgpu::CompositeAlphaMode::PreMultiplied,
                wgpu::CompositeAlphaMode::Opaque,
            ],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let format = pick_surface_format(&caps).unwrap();
        assert_eq!(format, wgpu::TextureFormat::Bgra8Unorm);
        assert_eq!(pick_color_space(&caps, format), wgpu::SurfaceColorSpace::Srgb);
        assert_eq!(pick_alpha_mode(&caps), wgpu::CompositeAlphaMode::Opaque);
        assert_eq!(
            pick_see_through_mode(&caps),
            Some(wgpu::CompositeAlphaMode::PreMultiplied)
        );
        assert!(!present_needs_linear(format, wgpu::SurfaceColorSpace::Srgb));
        assert!(present_needs_linear(
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::SurfaceColorSpace::Srgb
        ));
        assert!(present_needs_linear(
            wgpu::TextureFormat::Rgba16Float,
            wgpu::SurfaceColorSpace::Auto
        ));
        assert!(present_needs_linear(
            wgpu::TextureFormat::Rgba16Float,
            wgpu::SurfaceColorSpace::ExtendedSrgbLinear
        ));
    }
}
