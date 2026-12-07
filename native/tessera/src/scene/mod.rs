pub mod camera;
pub mod catalog;
pub mod layered;
pub mod quad;
pub mod shade;
pub mod rasterize;
pub mod blockstate;
pub mod capture;
mod end_portal;

pub use self::camera::Camera;

use self::quad::Affine;
use self::quad::Rescale;
use self::quad::ScreenQuad;
use crate::capture::lookup::{Capture, lookup_block};
use crate::diagnostics::Diagnostics;
use crate::direction::Quadrant;
use crate::resource::ResourceId;
use crate::resource::blockstate::{ModelPart, ModelState};
use crate::resource::cache::Caches;
use crate::resource::item::{Leaf, StaticContext};
use crate::resource::model::cache::missing_resolved;
use crate::resource::model::{Display, DisplayContext, Geometry, GuiLight, Model, Transform};
use crate::resource::texture::TextureSlot;
use crate::resource::texture::sprite::{Sprite, missing_sprite};
use crate::resource::tint::TintSource;
use crate::util::FastHashMap;
use image::RgbaImage;
use std::str::FromStr;
use std::sync::Arc;
use tessera_capture::model::RenderShape;
use thiserror::Error;

const FULL: ((f32, f32), (f32, f32)) = ((0.0, 0.0), (1.0, 1.0));

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("{0} has no geometry to render")]
    NoGeometry(ResourceId),
    #[error("No blockstate variant of {0} matches {1}")]
    NoVariant(ResourceId, String),
    #[error("{0} was not primed")]
    NotPrimed(ResourceId),
}

#[derive(Copy, Clone, Debug)]
pub enum Framing {
    Gui,
    Fit { margin: f32 },
}

#[derive(Copy, Clone, Debug)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub camera: Camera,
    pub framing: Framing,
}

impl RenderOptions {
    pub const fn new(size: u32) -> Self {
        Self::dimensions(size, size)
    }

    pub const fn dimensions(width: u32, height: u32) -> Self {
        Self { width, height, camera: Camera::Gui, framing: Framing::Gui }
    }

    pub const fn camera(mut self, camera: Camera) -> Self {
        self.camera = camera;
        self
    }

    pub const fn framing(mut self, framing: Framing) -> Self {
        self.framing = framing;
        self
    }

    pub const fn fit(self, margin: f32) -> Self {
        self.framing(Framing::Fit { margin })
    }
}

/// Output res of 2d texture items
#[derive(Copy, Clone, Debug)]
pub enum FlatResolution {
    /// Scaled to requested size
    Requested,
    /// Left at res of largest layer
    Native,
}

fn resolve_view(camera: Camera, display: &Display, default: Transform) -> Affine {
    match camera {
        Camera::Gui => Affine::gui(&display[DisplayContext::Gui as usize].unwrap_or(default)),
        Camera::Display(ctx) => {
            let fallback = if ctx == DisplayContext::Gui {
                default
            } else {
                Transform::IDENTITY
            };
            Affine::gui(&display[ctx as usize].unwrap_or(fallback))
        }
        Camera::Custom { yaw, pitch, roll, zoom, target } => Camera::custom_view(yaw, pitch, roll, zoom, target),
    }
}

pub struct Renderer {
    caches: Caches,
}

impl Renderer {
    pub fn new(caches: Caches) -> Self {
        Self { caches }
    }

    pub async fn render_model(&self, id: &ResourceId, options: RenderOptions) -> Result<RgbaImage, RenderError> {
        let model = self
            .caches
            .models
            .model(&self.caches.resources, id, self.diagnostics())
            .await;
        self.model(&model, &[], options, id).await
    }

    pub async fn render_blockstate(
        &self,
        id: &ResourceId,
        props: &str,
        options: RenderOptions,
    ) -> Result<RgbaImage, RenderError> {
        let query = blockstate::StateQuery::parse(props);
        let (shape, captured) = match lookup_block(id, &query, self.diagnostics()) {
            Some((shape, capture)) => (shape, Some(capture)),
            None => (RenderShape::Model, None),
        };

        let parts: Vec<ModelPart> = if shape == RenderShape::Model {
            let state = self
                .caches
                .block_states
                .get(id)
                .ok_or_else(|| RenderError::NotPrimed(id.clone()))?;
            let parts: Vec<ModelPart> = blockstate::parts(&state, &query).into_iter().cloned().collect();
            if parts.is_empty() {
                return Err(RenderError::NoVariant(id.clone(), props.to_owned()));
            }
            parts
        } else {
            Vec::new()
        };
        self.geometry(&parts, captured, Self::tints_for_block(id), options, id)
            .await
    }

    pub async fn render_item(
        &self,
        id: &ResourceId,
        options: RenderOptions,
        resolution: FlatResolution,
    ) -> Result<RgbaImage, RenderError> {
        let item = self
            .caches
            .items
            .get(id)
            .ok_or_else(|| RenderError::NotPrimed(id.clone()))?;
        let mut leaves = Vec::new();
        item.model.leaves(&StaticContext, &mut leaves);
        if leaves.is_empty() {
            return Err(RenderError::NoGeometry(id.clone()));
        }

        if let Some(flat) = Self::flat_layers(&leaves) {
            let mut layers = Vec::new();
            for (slots, tints) in flat {
                let (resources, textures, grass) = (&self.caches.resources, &self.caches.textures, &self.caches.color_maps.grass);
                layers.extend(layered::layers(resources, textures, slots, tints, grass, self.diagnostics()).await);
            }
            if matches!(options.camera, Camera::Gui | Camera::Display(DisplayContext::Gui)) {
                let scale_to = match resolution {
                    FlatResolution::Requested => Some((options.width, options.height)),
                    FlatResolution::Native => None,
                };
                return layered::composite(&layers, scale_to).ok_or_else(|| RenderError::NoGeometry(id.clone()));
            }
            let image = layered::composite(&layers, None).ok_or_else(|| RenderError::NoGeometry(id.clone()))?;
            let (display, local, light) = match leaves.first() {
                Some(Leaf::Model { model, local, .. }) => (&model.display, **local, model.gui_light),
                _ => (&[None; DisplayContext::COUNT], Affine::identity(), GuiLight::Side),
            };
            let view = resolve_view(options.camera, display, Transform::IDENTITY).after(&local);
            return Self::render_extruded(image, &view, light, options, id);
        }

        self.item_scene(&leaves, options, id).await
    }

    fn render_extruded(
        image: RgbaImage,
        view: &Affine,
        light: GuiLight,
        options: RenderOptions,
        subject: &ResourceId,
    ) -> Result<RgbaImage, RenderError> {
        let sprite = Arc::new(Sprite::from_image(Arc::new(image)));
        let shades = shade::shade_table(view.linear, light);
        let mut quads = Vec::new();
        quad::project_extruded(sprite, view, &shades, options.width, options.height, &mut quads);
        if quads.is_empty() {
            return Err(RenderError::NoGeometry(subject.clone()));
        }
        Self::frame(&mut quads, options.width, options.height, options.framing);
        Ok(rasterize::render_image(options.width, options.height, &mut quads, true))
    }

    fn flat_layers<'a>(leaves: &[Leaf<'a>]) -> Option<Vec<(&'a [TextureSlot], &'a [TintSource])>> {
        leaves
            .iter()
            .map(|leaf| match leaf {
                Leaf::Model { model, tints, .. } => {
                    // TODO transform on generated models (amethyst buds)
                    match &model.geometry {
                        Geometry::GeneratedItem(slots) => Some((&slots[..], *tints)),
                        _ => None,
                    }
                }
                _ => None, //TODO
            })
            .collect()
    }

    async fn item_scene(
        &self,
        leaves: &[Leaf<'_>],
        options: RenderOptions,
        subject: &ResourceId,
    ) -> Result<RgbaImage, RenderError> {
        let view = |display: &Display, local: &Affine| resolve_view(options.camera, display, Transform::IDENTITY).after(local);

        let mut quads = Vec::new();
        let mut elements = 0;
        for leaf in leaves {
            match leaf {
                Leaf::Model { model, tints, local } => {
                    let list = match &model.geometry {
                        Geometry::Cuboid(list) => list,
                        Geometry::Empty => continue,
                        Geometry::GeneratedItem(_) => {
                            // TODO
                            self.diagnostics()
                                .warn_keyed(subject, "mixed-composite", || "generated layer in a 3d model skipped");
                            continue;
                        }
                    };
                    let view = view(&model.display, local);
                    let shades = shade::shade_table(view.linear, model.gui_light);
                    let textures = self.sprites_for(model, subject).await;
                    let tints = shade::tint_table(tints, &self.caches.color_maps.grass);
                    elements += list.len();
                    quad::project(
                        list,
                        &textures,
                        &tints,
                        &ModelState::default(),
                        &view,
                        &shades,
                        options.width,
                        options.height,
                        &mut quads,
                    );
                }
                Leaf::Special { base, local, capture: Some(capture) } => {
                    let view = view(&base.display, local);
                    let shades = shade::shade_table(view.linear, base.gui_light);
                    let mats = capture::materials(&self.caches, *capture, &[], subject).await;
                    let shaders = capture::shaders(&self.caches, *capture, subject).await;
                    elements += capture::project(
                        *capture,
                        &mats,
                        &shaders,
                        &view,
                        shade::lights(base.gui_light),
                        &shades,
                        options.width,
                        options.height,
                        &mut quads,
                    );
                }
                Leaf::Special { base, local, .. } => {
                    let list = match &base.geometry {
                        Geometry::Cuboid(list) => list,
                        Geometry::Empty => continue,
                        Geometry::GeneratedItem(_) => {
                            // TODO
                            self.diagnostics()
                                .warn_keyed(subject, "mixed-composite", || "generated layer in a 3d model skipped");
                            continue;
                        }
                    };
                    let view = view(&base.display, local);
                    let shades = shade::shade_table(view.linear, base.gui_light);
                    let textures = self.sprites_for(base, subject).await;
                    elements += list.len();
                    quad::project(
                        list,
                        &textures,
                        &[],
                        &ModelState::default(),
                        &view,
                        &shades,
                        options.width,
                        options.height,
                        &mut quads,
                    );
                }
                Leaf::Missing => {
                    let model = missing_resolved();
                    let Geometry::Cuboid(list) = &model.geometry else { unreachable!() };
                    let view = view(&model.display, &Affine::identity());
                    let shades = shade::shade_table(view.linear, model.gui_light);
                    let textures = self.sprites_for(model, subject).await;
                    elements += list.len();
                    quad::project(
                        list,
                        &textures,
                        &[],
                        &ModelState::default(),
                        &view,
                        &shades,
                        options.width,
                        options.height,
                        &mut quads,
                    );
                }
            }
        }

        if quads.is_empty() {
            return Err(RenderError::NoGeometry(subject.clone()));
        }
        Self::frame(&mut quads, options.width, options.height, options.framing);
        let depth = rasterize::needs_depth(leaves.len(), elements, &quads);
        Ok(rasterize::render_image(options.width, options.height, &mut quads, depth))
    }

    fn frame(quads: &mut Vec<ScreenQuad>, width: u32, height: u32, framing: Framing) {
        if let Framing::Fit { margin } = framing {
            let rescale = Rescale::fit(quads, width as f32, height as f32, margin);
            quads.retain_mut(|quad| quad.rescale(rescale));
        }
    }

    async fn model(
        &self,
        model: &Arc<Model>,
        tints: &[TintSource],
        options: RenderOptions,
        subject: &ResourceId,
    ) -> Result<RgbaImage, RenderError> {
        match &model.geometry {
            Geometry::GeneratedItem(slots) => {
                if matches!(options.camera, Camera::Gui | Camera::Display(DisplayContext::Gui)) {
                    layered::render(
                        &self.caches.resources,
                        &self.caches.textures,
                        slots,
                        tints,
                        &self.caches.color_maps.grass,
                        options.width,
                        options.height,
                        self.diagnostics(),
                    )
                    .await
                    .ok_or_else(|| RenderError::NoGeometry(subject.clone()))
                } else {
                    let layers = layered::layers(
                        &self.caches.resources,
                        &self.caches.textures,
                        slots,
                        tints,
                        &self.caches.color_maps.grass,
                        self.diagnostics(),
                    )
                    .await;
                    let image = layered::composite(&layers, None).ok_or_else(|| RenderError::NoGeometry(subject.clone()))?;
                    let view = resolve_view(options.camera, &model.display, Transform::IDENTITY);
                    Self::render_extruded(image, &view, model.gui_light, options, subject)
                }
            }
            Geometry::Cuboid(_) => {
                let part = ModelPart { model: model.clone(), state: ModelState::default() };
                let resolved_tints = shade::tint_table(tints, &self.caches.color_maps.grass);
                self.geometry(std::slice::from_ref(&part), None, &resolved_tints, options, subject)
                    .await
            }
            Geometry::Empty => Err(RenderError::NoGeometry(subject.clone())),
        }
    }

    async fn geometry(
        &self,
        parts: &[ModelPart],
        captured: Option<Capture<'static>>,
        tints: &[u32],
        options: RenderOptions,
        subject: &ResourceId,
    ) -> Result<RgbaImage, RenderError> {
        let mut tables = Vec::with_capacity(parts.len());
        for part in parts {
            tables.push(self.sprites_for(&part.model, subject).await);
        }
        let (captured_materials, captured_shaders) = match captured {
            Some(captured) => (
                capture::materials(&self.caches, captured, tints, subject).await,
                capture::shaders(&self.caches, captured, subject).await,
            ),
            None => (Vec::new(), Vec::new()),
        };
        let (view, light) = match parts.first() {
            Some(part) => (
                resolve_view(options.camera, &part.model.display, Transform::BLOCK_GUI),
                part.model.gui_light,
            ),
            None => (
                resolve_view(options.camera, &[None; DisplayContext::COUNT], Transform::BLOCK_GUI),
                GuiLight::Side,
            ),
        };
        let shades = shade::shade_table(view.linear, light);

        let mut quads = Vec::new();
        let mut elements = 0;
        for (part, textures) in parts.iter().zip(&tables) {
            if let Geometry::Cuboid(list) = &part.model.geometry {
                elements += list.len();
                quad::project(
                    list, textures, tints, &part.state, &view, &shades, options.width, options.height, &mut quads,
                );
            }
        }
        if let Some(cap) = captured {
            elements += capture::project(
                cap,
                &captured_materials,
                &captured_shaders,
                &view,
                shade::lights(light),
                &shades,
                options.width,
                options.height,
                &mut quads,
            );
        }
        if quads.is_empty() {
            return Err(RenderError::NoGeometry(subject.clone()));
        }
        Self::frame(&mut quads, options.width, options.height, options.framing);
        let depth = rasterize::needs_depth(parts.len(), elements, &quads);
        Ok(rasterize::render_image(options.width, options.height, &mut quads, depth))
    }

    async fn sprites_for(&self, model: &Model, subject: &ResourceId) -> FastHashMap<String, Arc<Sprite>> {
        let mut out = FastHashMap::default();
        for (key, slot) in model.textures.iter() {
            let sprite = match ResourceId::from_str(&slot.sprite) {
                Err(_) => {
                    self.diagnostics().error(subject, || {
                        format!("Slot \"{key}\" is not a valid resource id: {}", slot.sprite)
                    });
                    missing_sprite().clone()
                }
                Ok(id) => {
                    let loaded = self
                        .caches
                        .textures
                        .sprite(&self.caches.resources, &id, Quadrant::R0, FULL.0, FULL.1)
                        .await;
                    match loaded {
                        Ok(sprite) => sprite,
                        Err(err) => {
                            self.diagnostics().error(subject, || format!("Slot \"{key}\": {err}"));
                            missing_sprite().clone()
                        }
                    }
                }
            };
            out.insert(key.clone(), sprite);
        }
        out
    }

    /// [ref](https://mcsrc.dev/2/26.2/net/minecraft/client/color/block/BlockColors)
    /// [ref](https://mcsrc.dev/2/26.2/net/minecraft/client/color/block/BlockTintSources)
    #[rustfmt::skip]
    fn tints_for_block(block: &ResourceId) -> &'static [u32] {
        if block.namespace != "minecraft" {
            return &[];
        }
        const GRASS: u32 = 0xFF7CBD6B;

        match block.path.as_ref() {
            "grass_block" | "short_grass" | "fern" | "potted_fern" | "bush" | "tall_grass" | "large_fern" => &[GRASS],
            "pink_petals" | "wildflowers" => &[0xFFFFFFFF, GRASS],
            "spruce_leaves" => &[0xFF619961],
            "birch_leaves" => &[0xFF80A755],
            "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves" | "mangrove_leaves" | "vine" => &[0xFF48B518],
            "leaf_litter" => &[0xFF5C3C32],
            "water" | "water_cauldron" | "bubble_column" => &[0xFF3F76E4],
            "sugar_cane" => &[0xFFFFFFFF],
            "redstone_wire" => &[0xFF4C0000],
            "attached_pumpkin_stem" | "attached_melon_stem" => &[0xFFE0C71C],
            "pumpkin_stem" | "melon_stem" => &[0xFF00FF00],
            "lily_pad" => &[0xFF71C35C],
            _ => &[],
        }
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        self.caches.diagnostics()
    }
}
