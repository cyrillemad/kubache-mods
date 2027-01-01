//! The light of the wires and gates, drawn over their dark form. A section has one mesh whose corners name
//! the sources of their wire; the strengths of all sources are in one buffer. A signal that
//! changes writes one number there, and the shader works out the same as `circuit_rules::net`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use mod_api::{
    BindEntry, BindGroupLayout, BindingKind, BufferError, ClientHost, DrawBindings, Identifier,
    MeshBufferInit, MeshDescriptor, MeshDraw, MeshRef, PipelineBlend, PrepareRenderBuffersEvent,
    PreparedWorldDraw, RegisterRenderPipelinesEvent, RenderAssets, RenderLevelStage,
    RenderLevelStageEvent, RenderPipeline, RenderPipelineRef, StagePass, StorageBufferDescriptor,
    StorageBufferRef, VertexAttributeFormat, VertexFormat, VertexStepMode, WorldDepth,
};

use circuit_rules::geometry::Side;

use crate::look::{self, Client, Section};
use crate::shape::vector;

const STAGE: RenderLevelStage = RenderLevelStage::AfterOpaqueBlocks;
const PIPELINE: &str = "kubache_circuits:glow";
/// In blocks from the camera; the shader ends the glow there. Further off only the form is seen.
const FAR: f64 = 64.0;
/// In sixteenths of a block over the form of the wire.
const LIFT: f32 = 1.0 / 16.0;
/// The bytes of a corner.
const STRIDE: u32 = 24;

/// Writes of strengths and sections built since the start, for `/circuits_debug info`.
pub static WRITES: AtomicU64 = AtomicU64::new(0);
pub static BUILT: AtomicU64 = AtomicU64::new(0);

struct Lit {
    mesh: MeshRef,
    corners: u32,
    pairs: StorageBufferRef,
    pair_bytes: u64,
}

#[derive(Default)]
struct Gpu {
    pipeline: Option<RenderPipelineRef>,
    sections: HashMap<Section, Lit>,
    strengths: Option<(StorageBufferRef, usize)>,
    draws: Vec<PreparedWorldDraw>,
    /// The failure that was logged last.
    told: String,
}

static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Gpu) -> R) -> R {
    let mut gpu = GPU.lock().unwrap_or_else(PoisonError::into_inner);
    f(gpu.get_or_insert_default())
}

pub fn register(event: &mut RegisterRenderPipelinesEvent<'_>) {
    let vertex = VertexFormat::builder(VertexStepMode::Vertex)
        .attribute("Position", VertexAttributeFormat::Float32x3)
        .attribute("Sources", VertexAttributeFormat::Uint32x2)
        .attribute("Shade", VertexAttributeFormat::Float32)
        .build();
    let origin = VertexFormat::builder(VertexStepMode::Instance)
        .attribute("Origin", VertexAttributeFormat::Sint32x3)
        .build();
    let storage = |name: &str| {
        let kind = BindingKind::StorageBuffer {
            read_only: true,
            min_size: 4,
        };
        BindEntry::new(name, kind)
    };
    let layout = BindGroupLayout::builder()
        .entry(storage("Pairs"))
        .entry(storage("Strengths"))
        .build();
    let ids = (
        Identifier::parse(PIPELINE),
        Identifier::parse("kubache_circuits:core/glow"),
    );
    let ((Ok(vertex), Ok(origin), Ok(layout)), (Ok(id), Ok(shader))) =
        ((vertex, origin, layout), ids)
    else {
        log::error!("Kubache Circuits: wires do not glow: the pipeline is refused");
        return;
    };
    // No `geometry_class`: a shader pack would put its own program in place of this one.
    event.register(
        RenderPipeline::new(id, shader, PipelineBlend::Opaque, WorldDepth::Tested)
            .vertex_binding(0, vertex)
            .vertex_binding(1, origin)
            .bind_group_layout(layout)
            .depth_write(true)
            .cull(false),
    );
}

/// The resources were loaded. The meshes may be gone with the old ones.
pub fn load(assets: &dyn RenderAssets) {
    let pipeline = Identifier::parse(PIPELINE).ok();
    let pipeline = pipeline.and_then(|id| assets.render_pipeline(&id).ok());
    if pipeline.is_none() {
        log::error!("Kubache Circuits: wires do not glow: there is no pipeline");
    }
    with(|gpu| {
        gpu.pipeline = pipeline;
        look::with(|client| client.dull.extend(gpu.sections.keys()));
    });
}

pub fn prepare(host: &dyn ClientHost, event: &mut PrepareRenderBuffersEvent<'_>) {
    with(|gpu| {
        gpu.draws.clear();
        if let Err(why) = look::with(|client| gpu.update(host, client)) {
            gpu.fail(why);
        }
        gpu.draw(event);
    });
}

pub fn render(event: &mut RenderLevelStageEvent<'_>) {
    if event.stage != STAGE {
        return;
    }
    let draws = with(|gpu| std::mem::take(&mut gpu.draws));
    if let StagePass::World(pass) = event.context.pass() {
        for draw in draws {
            if let Err(e) = pass.draw(draw) {
                with(|gpu| gpu.fail(format!("{e:?}")));
            }
        }
    }
}

impl Gpu {
    /// Logs a failure once, not with every frame.
    fn fail(&mut self, why: String) {
        if self.told != why {
            log::error!("Kubache Circuits: wires do not glow: {why}");
            self.told = why;
        }
    }

    fn update(&mut self, host: &dyn ClientHost, client: &mut Client) -> Result<(), String> {
        for section in std::mem::take(&mut client.dull) {
            if let Some(old) = self.sections.remove(&section) {
                // They may be gone with the resources already.
                let _ = old.mesh.release(host);
                let _ = old.pairs.release(host);
            }
            if let Some(lit) = build(host, client, section)? {
                self.sections.insert(section, lit);
            }
        }
        self.write(host, client).map_err(|e| format!("{e:?}"))
    }

    fn write(&mut self, host: &dyn ClientHost, client: &mut Client) -> Result<(), BufferError> {
        let needed = client.strengths.len();
        if self.strengths.is_none_or(|(_, room)| room < needed) {
            if let Some((old, _)) = self.strengths.take() {
                let _ = old.release(host);
            }
            let room = needed.next_power_of_two().max(256);
            let size = StorageBufferDescriptor::new(room as u64 * 4);
            self.strengths = Some((host.create_storage_buffer(&size)?, room));
            client.moved = (needed > 0).then(|| (0, needed - 1));
        }
        if let (Some((first, last)), Some((buffer, _))) = (client.moved, self.strengths) {
            let bytes: Vec<u8> = client.strengths[first..=last]
                .iter()
                .flat_map(|strength| strength.to_le_bytes())
                .collect();
            if let Err(e) = buffer.write_range(host, first as u64 * 4, &bytes) {
                // Another graphics device: everything has to be made again.
                self.strengths = None;
                client.dull.extend(self.sections.keys());
                return Err(e);
            }
            client.moved = None;
            WRITES.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn draw(&mut self, event: &mut PrepareRenderBuffersEvent<'_>) {
        let (Some(pipeline), Some((strengths, room))) = (self.pipeline, self.strengths) else {
            return;
        };
        let camera = event.view.camera_position();
        let mut failed = None;
        for (section, lit) in &self.sections {
            let nearest = (0..3).map(|i| {
                let low = f64::from(section[i]) * 16.0;
                (camera[i] - camera[i].clamp(low, low + 16.0)).powi(2)
            });
            if nearest.sum::<f64>() > FAR * FAR {
                continue;
            }
            let bindings = DrawBindings::new()
                .storage_buffer("Pairs", lit.pairs.slice(0, lit.pair_bytes))
                .storage_buffer("Strengths", strengths.slice(0, room as u64 * 4));
            let corners = MeshDraw::vertices(0..lit.corners).with_instances(0..1);
            match event
                .context
                .draw_mesh(STAGE, pipeline, lit.mesh, corners, &bindings)
            {
                Ok(draw) => self.draws.push(draw),
                Err(e) => failed = Some((*section, format!("{e:?}"))),
            }
        }
        if let Some((section, why)) = failed {
            self.fail(why);
            look::with(|client| client.dull.insert(section));
        }
    }
}

/// How light the glow is on this side of a part.
pub fn shade(side: Side) -> f32 {
    let out = vector(side);
    1.0 - 0.2 * out[0].abs() - 0.1 * out[2].abs() + 0.15 * out[1].min(0.0)
}

/// The colour of a signal where the shader cannot draw it: that of `glow.fsh` without its grain.
pub fn colour(signal: u8, shade: f32) -> u32 {
    let glow = (f32::from(signal) / 255.0).sqrt();
    let channels = [(0.42, 1.0), (0.06, 0.22), (0.03, 0.10)];
    channels.into_iter().fold(0, |rgb, (faint, full)| {
        let channel = (faint + (full - faint) * glow) * shade * 255.0;
        rgb << 8 | channel as u32
    })
}

fn build(
    host: &dyn ClientHost,
    client: &mut Client,
    section: Section,
) -> Result<Option<Lit>, String> {
    let quads = client.quads(section, true).into_iter();
    let quads: Vec<_> = quads
        .map(|seen| (seen.block, seen.look.clone(), seen.quad, seen.lamp))
        .collect();
    let (mut corners, mut pairs) = (Vec::new(), Vec::new());
    let mut last = None;
    for (pos, look, quad, lamp) in quads {
        let wire = (pos, look);
        if last.as_ref().is_none_or(|(known, _)| *known != wire) {
            let first = pairs.len() as u32;
            pairs.extend(client.pairs(&wire.1));
            last = Some((wire, [first, pairs.len() as u32 - first]));
        }
        let Some((_, sources)) = &last else {
            continue;
        };
        if sources[1] == 0 {
            continue;
        }
        // A wire has at most sixteen sources; over their count is the lamp of a gate, from 1.
        let lamp = lamp.map_or(0, |lamp| u32::from(lamp) + 1);
        let sources = [sources[0], sources[1] | lamp << 8];
        let out = vector(quad.side);
        let shade = shade(quad.side);
        for corner in quad.corners {
            for i in 0..3 {
                let at = (pos[i] - section[i] * 16) as f32 + (corner[i] + out[i] * LIFT) / 16.0;
                corners.extend(at.to_le_bytes());
            }
            corners.extend(sources.iter().flat_map(|n| n.to_le_bytes()));
            corners.extend(shade.to_le_bytes());
        }
    }
    if corners.is_empty() {
        return Ok(None);
    }
    BUILT.fetch_add(1, Ordering::Relaxed);
    let origin: Vec<u8> = section
        .iter()
        .flat_map(|c| (c * 16).to_le_bytes())
        .collect();
    let buffers = [
        MeshBufferInit::from_bytes(STRIDE, &corners),
        MeshBufferInit::from_bytes(12, &origin),
    ];
    let mesh = host
        .create_mesh(&MeshDescriptor::new(&buffers))
        .map_err(|e| format!("{e:?}"))?;
    let bytes: Vec<u8> = pairs.iter().flat_map(|pair| pair.to_le_bytes()).collect();
    let size = StorageBufferDescriptor::new(bytes.len() as u64);
    let buffer = host
        .create_storage_buffer(&size)
        .map_err(|e| format!("{e:?}"))?;
    buffer
        .write_range(host, 0, &bytes)
        .map_err(|e| format!("{e:?}"))?;
    Ok(Some(Lit {
        mesh,
        corners: corners.len() as u32 / STRIDE,
        pairs: buffer,
        pair_bytes: bytes.len() as u64,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_has_the_colours_of_the_shader() {
        let channels = |rgb: u32| [16, 8, 0].map(|bits| (rgb >> bits & 0xFF) as i32);
        for (signal, expected) in [(0, 0x6B_0F08), (255, 0xFF_381A)] {
            let (got, expected) = (channels(colour(signal, 1.0)), channels(expected));
            let off = got.iter().zip(expected).map(|(a, b)| (a - b).abs()).max();
            assert!(off <= Some(1), "{signal}: {got:?} is not {expected:?}");
        }
        assert!(colour(255, shade(Side::East)) < colour(255, shade(Side::Up)));
    }
}
