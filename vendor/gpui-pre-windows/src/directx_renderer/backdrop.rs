//! minimal-code backdrop blur: frosted glass behind a marked quad.
//!
//! This file is not part of upstream gpui. GPUI has no primitive for a backdrop
//! blur, so the app marks an ordinary [`Quad`] (see [`is_backdrop_blur`]). On
//! other platforms that quad is invisible. Here, when the quad is reached in
//! drawing order, everything below it is already in the render target, so
//! that area is copied, shrunk, blurred in two gaussian passes and put back
//! inside the pane's rounded corners. The quad itself is not drawn, and
//! everything painted after it is drawn on top as usual.
//!
//! The mark, all on `Quad::border_color` of a quad without border widths:
//! - `h` is [`BACKDROP_BLUR_MARK`], a hue no real color has;
//! - `s` is the blur's standard deviation in device pixels;
//! - `l` is the pane's corner radius in device pixels;
//! - `a` is 0, so the mark never shows.
//!
//! The quad's `bounds` (clipped by its `content_mask`) are the blurred area.
//! It must be a plain rectangle with a background that is not transparent,
//! otherwise GPUI splits or drops it before it reaches the renderer.

use super::*;

/// The hue that marks a backdrop blur. Real colors have hues from 0 to 1.
pub(super) const BACKDROP_BLUR_MARK: f32 = -7_777.0;
/// The format of the shrunk and blurred copies; floats avoid banding.
const SMALL_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

/// Whether this quad asks for a backdrop blur instead of being drawn.
pub(super) fn is_backdrop_blur(quad: &Quad) -> bool {
    let mark = quad.border_color;
    mark.h == BACKDROP_BLUR_MARK
        && mark.a == 0.0
        && mark.s.is_finite()
        && mark.l.is_finite()
        && quad.border_widths == Edges::default()
}

/// Mirrors `BackdropParams` in shaders.hlsl.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct BackdropParams {
    target_rect: [f32; 4],
    target_size: [f32; 2],
    pass: u32,
    factor: u32,
    region: [i32; 4],
    pane: [f32; 4],
    small_size: [i32; 2],
    sigma: f32,
    corner_radius: f32,
}

/// A texture the passes read from and, unless it is the copy, draw into.
struct Target {
    texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
}

impl Target {
    fn new(device: &ID3D11Device, size: (u32, u32), format: DXGI_FORMAT, drawn: bool) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32
                | if drawn {
                    D3D11_BIND_RENDER_TARGET.0 as u32
                } else {
                    0
                },
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        let mut view = None;
        let mut target = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.as_ref().context("creating backdrop texture")?;
            device.CreateShaderResourceView(texture, None, Some(&mut view))?;
            if drawn {
                device.CreateRenderTargetView(texture, None, Some(&mut target))?;
            }
        }
        Ok(Self {
            texture: texture.context("creating backdrop texture")?,
            view,
            target,
        })
    }
}

/// Textures sized for one window size; replaced only when that changes.
struct Targets {
    size: (u32, u32),
    /// The render target as it was when the blur was reached, full size.
    copy: Target,
    /// Two half-size textures the passes draw into in turn.
    small: [Target; 2],
}

pub(super) struct BackdropPipeline {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    params: Option<ID3D11Buffer>,
    sampler: Option<ID3D11SamplerState>,
    blend_state: ID3D11BlendState,
    depth_stencil_state: ID3D11DepthStencilState,
    targets: Option<Targets>,
}

impl BackdropPipeline {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let vertex = {
            let raw_shader = RawShaderBytes::new(ShaderModule::Backdrop, ShaderTarget::Vertex)?;
            create_vertex_shader(device, raw_shader.as_bytes())?
        };
        let fragment = {
            let raw_shader = RawShaderBytes::new(ShaderModule::Backdrop, ShaderTarget::Fragment)?;
            create_fragment_shader(device, raw_shader.as_bytes())?
        };
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_ALWAYS,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: D3D11_FLOAT32_MAX,
        };
        // Nothing above the first blur is in the depth buffer yet, see `opaque_quad_limit`.
        let depth_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            ..Default::default()
        };
        let mut sampler = None;
        let mut depth_stencil_state = None;
        unsafe {
            device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
            device.CreateDepthStencilState(&depth_desc, Some(&mut depth_stencil_state))?;
        }
        Ok(Self {
            vertex,
            fragment,
            params: create_constant_buffer::<BackdropParams>(device)?,
            sampler,
            // Each pass writes its result as is; the last one blends by itself.
            blend_state: create_opaque_blend_state(device)?,
            depth_stencil_state: depth_stencil_state.context("creating backdrop depth state")?,
            targets: None,
        })
    }

    fn prepare_targets(&mut self, device: &ID3D11Device, size: (u32, u32)) -> Result<()> {
        if self.targets.as_ref().is_none_or(|targets| targets.size != size) {
            self.targets = None;
            let small = (size.0.div_ceil(2), size.1.div_ceil(2));
            self.targets = Some(Targets {
                size,
                copy: Target::new(device, size, RENDER_TARGET_FORMAT, false)?,
                small: [
                    Target::new(device, small, SMALL_FORMAT, true)?,
                    Target::new(device, small, SMALL_FORMAT, true)?,
                ],
            });
        }
        Ok(())
    }
}

impl DirectXRenderer {
    /// Draws the quads in `range`, blurring the backdrop wherever a quad asks for it.
    pub(super) fn draw_quads_with_backdrops(&mut self, scene: &Scene, range: Range<usize>) -> Result<()> {
        let mut start = range.start;
        for index in range.clone() {
            let quad = &scene.quads[index];
            if is_backdrop_blur(quad) {
                self.draw_quads(start, index - start)?;
                self.draw_backdrop_blur(quad)?;
                self.set_viewport_depth_range(0.0, 1.0)?;
                start = index + 1;
            }
        }
        self.draw_quads(start, range.end - start)
    }

    fn draw_backdrop_blur(&mut self, quad: &Quad) -> Result<()> {
        let sigma = quad.border_color.s.clamp(0.5, 64.0);
        let corner_radius = quad.border_color.l.max(0.0);
        let size = (self.width, self.height);

        // Only the clipped quad is certain to be complete below it.
        let clip = quad.bounds.intersect(&quad.content_mask.bounds);
        let left = clip.origin.x.0.floor().max(0.0) as i32;
        let top = clip.origin.y.0.floor().max(0.0) as i32;
        let right = (clip.origin.x.0 + clip.size.width.0).ceil().min(size.0 as f32) as i32;
        let bottom = (clip.origin.y.0 + clip.size.height.0).ceil().min(size.1 as f32) as i32;
        if right <= left || bottom <= top {
            return Ok(());
        }
        let region = [left, top, right - left, bottom - top];
        // Shrinking keeps the gaussian short; the blur hides the lost detail.
        let factor = (sigma / 3.0).ceil().clamp(2.0, 8.0) as i32;
        let small_size = [
            (region[2] + factor - 1) / factor,
            (region[3] + factor - 1) / factor,
        ];

        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let render_target = resources.render_target.as_ref().context("render target missing")?;
        let context = &devices.device_context;
        self.pipelines.backdrop.prepare_targets(&devices.device, size)?;
        let pipeline = &self.pipelines.backdrop;
        let params_buffer = pipeline.params.clone().context("backdrop params missing")?;
        let targets = pipeline.targets.as_ref().context("backdrop textures missing")?;
        let small_texture = (size.0.div_ceil(2) as f32, size.1.div_ceil(2) as f32);

        let mut params = BackdropParams {
            factor: factor as u32,
            region,
            pane: [
                quad.bounds.origin.x.0,
                quad.bounds.origin.y.0,
                quad.bounds.size.width.0,
                quad.bounds.size.height.0,
            ],
            small_size,
            sigma: sigma / factor as f32,
            corner_radius,
            ..Default::default()
        };
        let small_viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: small_texture.0,
            Height: small_texture.1,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let small_rect = [0.0, 0.0, small_size[0] as f32, small_size[1] as f32];
        let no_views: [Option<ID3D11ShaderResourceView>; 2] = [None, None];

        unsafe {
            let source = D3D11_BOX {
                left: left as u32,
                top: top as u32,
                front: 0,
                right: right as u32,
                bottom: bottom as u32,
                back: 1,
            };
            context.CopySubresourceRegion(
                &targets.copy.texture,
                0,
                left as u32,
                top as u32,
                0,
                render_target,
                0,
                Some(&source),
            );

            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&pipeline.vertex, None);
            context.PSSetShader(&pipeline.fragment, None);
            context.OMSetBlendState(&pipeline.blend_state, None, 0xFFFFFFFF);
            context.OMSetDepthStencilState(&pipeline.depth_stencil_state, 0);
            context.VSSetConstantBuffers(2, Some(slice::from_ref(&pipeline.params)));
            context.PSSetConstantBuffers(2, Some(slice::from_ref(&pipeline.params)));
            context.PSSetSamplers(1, Some(slice::from_ref(&pipeline.sampler)));
            context.RSSetViewports(Some(slice::from_ref(&small_viewport)));
        }

        // Shrink, blur across, blur down: copy -> small[0] -> small[1] -> small[0].
        let passes = [
            (0, &targets.copy, &targets.small[0]),
            (1, &targets.small[0], &targets.small[1]),
            (2, &targets.small[1], &targets.small[0]),
        ];
        for (pass, source, target) in passes {
            params.pass = pass;
            params.target_rect = small_rect;
            params.target_size = [small_texture.0, small_texture.1];
            update_buffer(context, &params_buffer, &[params])?;
            unsafe {
                context.PSSetShaderResources(4, Some(&no_views));
                context.OMSetRenderTargets(Some(slice::from_ref(&target.target)), None);
                context.PSSetShaderResources(4, Some(slice::from_ref(&source.view)));
                context.Draw(4, 0);
            }
        }

        // Back into the window, inside the pane only.
        params.pass = 3;
        params.target_rect = [left as f32, top as f32, region[2] as f32, region[3] as f32];
        params.target_size = [size.0 as f32, size.1 as f32];
        update_buffer(context, &params_buffer, &[params])?;
        unsafe {
            context.OMSetRenderTargets(
                Some(slice::from_ref(&resources.render_target_view)),
                resources.depth_stencil_view.as_ref(),
            );
            context.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
            context.PSSetShaderResources(4, Some(&[targets.small[0].view.clone(), targets.copy.view.clone()]));
            context.Draw(4, 0);
            // The quads drawn next set their own shaders, blend and depth
            // state; slots 4, 5, b2 and s1 are used by nothing else.
            context.PSSetShaderResources(4, Some(&no_views));
        }
        Ok(())
    }
}
