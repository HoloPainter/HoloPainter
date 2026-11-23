use anyhow::{Result, anyhow, ensure};
use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::wgpu;

use super::{
    feature::{FilterFeature, FilterFeatureDeps},
    packing::validate_filter_working_set,
    shared::{create_rgba_texture, resolve_filter_selection_view, validate_filter_targets},
};
use crate::{
    core::{
        render_report::RenderMetrics,
        selection::ActiveSelection,
        stroke::PaintSurfaceSet,
        surface::PaintSurfaceId,
        surface_filter::{BLUR_2D_MAX_RADIUS_PX, BLUR_2D_MIN_RADIUS_PX, SurfaceFilterDomain},
    },
    renderer::{
        document::surfaces::SurfaceEditContext,
        gpu::frame::GpuFrame,
        mutation::MutationLog,
        report::{CommandResult, record_surface_prepare_metrics},
    },
};

pub(super) struct Blur2dPipelines {
    horizontal: wgpu::ComputePipeline,
    vertical: wgpu::ComputePipeline,
}

impl Blur2dPipelines {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blur_2d"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../../shaders/blur_2d.wgsl").into()),
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            horizontal: pipeline("horizontal"),
            vertical: pipeline("vertical"),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    radius: f32,
    selection_enabled: u32,
    scalar: u32,
    pad: u32,
}

pub(super) fn execute(
    feature: &FilterFeature,
    frame: &mut GpuFrame,
    deps: &mut FilterFeatureDeps<'_>,
    surfaces: &[PaintSurfaceId],
    radius_px: f32,
    selection: &ActiveSelection,
) -> Result<CommandResult> {
    ensure!(
        radius_px.is_finite()
            && (BLUR_2D_MIN_RADIUS_PX..=BLUR_2D_MAX_RADIUS_PX).contains(&radius_px),
        "invalid Blur 2D radius"
    );
    let targets = validate_filter_targets(deps, surfaces, "Blur 2D")?;
    // All scratch textures encoded into this frame remain alive until submission.
    let bytes: u64 = surfaces
        .iter()
        .map(|s| {
            let size = targets.material_sizes[s.material_index().as_usize()];
            u64::from(size[0]) * u64::from(size[1]) * 12
        })
        .sum();
    validate_filter_working_set("Blur 2D", bytes, 0)?;
    let mut mutations = MutationLog::default();
    let mut metrics = RenderMetrics::default();
    let mut edit = SurfaceEditContext::new(&mut *deps.surfaces, &mut mutations);
    for surface in surfaces {
        let stats = edit.prepare_edit_surface_for_frame(deps.gpu, frame, *surface)?;
        record_surface_prepare_metrics(&mut metrics, &stats);
        let target = edit
            .edit_surface_target(*surface)
            .ok_or_else(|| anyhow!("Blur 2D target is not resident: {surface:?}"))?;
        let size = target.texture_size;
        let source = create_rgba_texture(
            deps.gpu.device(),
            size,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            "blur_2d_source",
        );
        let intermediate = deps.gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("blur_2d_intermediate"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let intermediate_view = intermediate.create_view(&Default::default());
        frame.encoder().copy_texture_to_texture(
            target.texture.as_image_copy(),
            source.texture.as_image_copy(),
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
        let (selection_view, selection_enabled) = resolve_filter_selection_view(
            deps.selections,
            selection,
            surface.material_index().as_usize(),
            &source.view,
        )?;
        let uniform = frame.create_buffer_from_slice(
            deps.gpu.device(),
            "blur_2d_params",
            wgpu::BufferUsages::UNIFORM,
            &[Params {
                radius: radius_px,
                selection_enabled,
                scalar: u32::from(targets.domain == SurfaceFilterDomain::Scalar),
                pad: 0,
            }],
        );
        let horizontal = deps
            .gpu
            .device()
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blur_2d_horizontal"),
                layout: &feature
                    .pipelines
                    .blur_2d
                    .horizontal
                    .get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&source.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&intermediate_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
        let vertical = deps
            .gpu
            .device()
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blur_2d_vertical"),
                layout: &feature.pipelines.blur_2d.vertical.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&source.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&intermediate_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(target.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(selection_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
        for (pipeline, bindings) in [
            (&feature.pipelines.blur_2d.horizontal, &horizontal),
            (&feature.pipelines.blur_2d.vertical, &vertical),
        ] {
            let mut pass = frame
                .encoder()
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("blur_2d"),
                    timestamp_writes: None,
                });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        }
    }
    edit.resolve_mask_edit_proxies_into_frame(deps.gpu, frame, surfaces.iter().copied())?;
    edit.record_committed_surface_damage(&PaintSurfaceSet::from_vec(surfaces.to_vec()), None);
    drop(edit);
    Ok(CommandResult::new(mutations, metrics))
}
