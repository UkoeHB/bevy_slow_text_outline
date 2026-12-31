use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::sync_world::TemporaryRenderEntity;
use bevy::render::Extract;
use bevy::sprite::Anchor;
use bevy::sprite_render::{
    ExtractedSlice, ExtractedSlices, ExtractedSprite, ExtractedSpriteKind, ExtractedSprites,
};
use bevy::text::{EditableText, PositionedGlyph, TextBounds, TextLayoutInfo};
use bevy::ui::ComputedStackIndex;
use bevy::ui_render::{
    stack_z_offsets, ExtractedGlyph, ExtractedUiItem, ExtractedUiNode, ExtractedUiNodes, UiCameraMap,
};

use crate::prelude::TextOutline;

//-------------------------------------------------------------------------------------------------------------------

fn calculate_text_scroll_clip(
    editable_text: Option<&EditableText>,
    maybe_clip: Option<&CalculatedClip>,
    uinode: &ComputedNode,
    global_transform: &UiGlobalTransform,
) -> Option<CalculatedClip>
{
    if editable_text.is_some() {
        Some(
            maybe_clip
                .cloned()
                .unwrap_or_default()
                .with_rect(uinode.content_box(), global_transform),
        )
    } else {
        maybe_clip.cloned()
    }
}

//-------------------------------------------------------------------------------------------------------------------

fn spawn_text_outline_shadows<G>(
    start: &mut usize,
    glyphs: &mut Vec<G>,
    scale_factor: f32,
    max_width: u16,
    outline: &TextOutline,
    text_layout_info: &TextLayoutInfo,
    aa_cache: &mut Vec<G>,
    make_glyph: impl Fn(LinearRgba, Vec2, Vec2, Rect) -> G,
    mut add_batch: impl FnMut(LinearRgba, AssetId<Image>, usize, usize, &mut Vec<G>),
)
{
    let preclamped_width = (outline.width * scale_factor).ceil() as i32;
    let width = preclamped_width.min(max_width as i32);
    let width_pow2 = width.pow(2);
    let aa_factor = outline.anti_aliasing.unwrap_or(1.0);
    let color: LinearRgba = outline.color.into();
    let mut aa_color = color;
    aa_color.alpha *= aa_factor;
    let mut len = 0;

    for (i, PositionedGlyph { position, atlas_info, .. }) in text_layout_info.glyphs.iter().enumerate() {
        let rect = atlas_info.rect;

        for offset_x in -width..=width {
            // Adjust height to follow a radial pattern.
            let height = ((width_pow2 - offset_x.pow(2)).abs() as f32).sqrt().ceil() as i32;

            for offset_y in -height..=height {
                if offset_x == 0 && offset_y == 0 {
                    continue;
                }

                let offset = Vec2 { x: offset_x as f32, y: offset_y as f32 };

                if aa_factor != 1.0 && offset_y.abs() == height {
                    let aa_glyph = (make_glyph)(aa_color, offset, *position, rect);
                    aa_cache.push(aa_glyph);
                } else {
                    let glyph = (make_glyph)(color, offset, *position, rect);
                    glyphs.push(glyph);
                    len += 1;
                }
            } // y offset
        } // x offset

        if text_layout_info
            .glyphs
            .get(i + 1)
            .is_none_or(|info| info.atlas_info.texture != atlas_info.texture)
        {
            if len > 0 {
                (add_batch)(color, atlas_info.texture, *start, len, glyphs);
                *start += len;
                len = 0;
            }

            let aa_len = aa_cache.len();
            for aa_glyph in aa_cache.drain(..) {
                glyphs.push(aa_glyph);
            }

            if aa_len > 0 {
                (add_batch)(aa_color, atlas_info.texture, *start, aa_len, glyphs);
                *start += aa_len;
            }
        }
    }
}

//-------------------------------------------------------------------------------------------------------------------

#[derive(Resource)]
pub struct TextOutlineMaxWidth
{
    pub(crate) max_width: u16,
}

//-------------------------------------------------------------------------------------------------------------------

pub fn extract_ui_text_outlines(
    mut aa_glyph_cache: Local<Vec<ExtractedGlyph>>,
    mut commands: Commands,
    max_width: Res<TextOutlineMaxWidth>,
    extracted_uinodes: ResMut<ExtractedUiNodes>,
    uinode_query: Extract<
        Query<(
            Entity,
            &ComputedNode,
            &ComputedUiTargetCamera,
            &ComputedStackIndex,
            &UiGlobalTransform,
            &InheritedVisibility,
            Option<&CalculatedClip>,
            &TextLayoutInfo,
            &TextOutline,
            Option<&EditableText>,
        )>,
    >,
    camera_map: Extract<UiCameraMap>,
)
{
    aa_glyph_cache.clear();
    let max_width = max_width.max_width;
    let extracted_uinodes = extracted_uinodes.into_inner();
    let mut camera_mapper = camera_map.get_mapper();

    let mut glyphs = vec![];
    let mut start = 0;

    for (
        entity,
        uinode,
        target,
        stack_index,
        global_transform,
        inherited_visibility,
        maybe_clip,
        text_layout_info,
        outline,
        editable_text,
    ) in extracted_uinodes
        .changed
        .iter()
        .flat_map(|main_entity| uinode_query.get(main_entity.entity()).ok())
    {
        // Skip if not visible or if size is set to zero (e.g. when a parent is set to `Display::None`)
        if !inherited_visibility.get() || uinode.is_empty() || outline.width == 0.0 {
            continue;
        }

        let Some(extracted_camera_entity) = camera_mapper.map(target) else {
            continue;
        };

        let transform = Affine2::from(*global_transform)
            * Affine2::from_translation(
                uinode.content_box().min - editable_text.map_or(Vec2::ZERO, |text| text.viewport.offset),
            );

        let clip = calculate_text_scroll_clip(editable_text, maybe_clip, uinode, global_transform);

        spawn_text_outline_shadows::<ExtractedGlyph>(
            &mut start,
            &mut glyphs,
            1.0 / uinode.inverse_scale_factor(),
            max_width,
            outline,
            text_layout_info,
            &mut aa_glyph_cache,
            |color, offset, position, rect| {
                // let transform =
                //     global_transform.affine() * Mat4::from_translation((-0.5 * uinode.size() +
                // offset).extend(0.));
                ExtractedGlyph { color, translation: position + offset, rect }
            },
            |_color, image, _start, _len, glyphs| {
                extracted_uinodes
                    .uinodes
                    .entry(entity.into())
                    .or_insert_with(|| (extracted_camera_entity, Default::default()))
                    .1
                    .insert(
                        commands.spawn_empty().id(),
                        ExtractedUiNode {
                            transform,
                            z_order: **stack_index as f32 + stack_z_offsets::TEXT,
                            image,
                            clip: clip.clone(),
                            item: ExtractedUiItem::Glyphs { glyphs: std::mem::take(glyphs) },
                        },
                    );
            },
        );
    }
}

//-------------------------------------------------------------------------------------------------------------------

pub fn extract_2d_text_outlines(
    mut moved_sprites_cache: Local<Vec<ExtractedSprite>>,
    mut moved_slices_cache: Local<Vec<ExtractedSlice>>,
    mut aa_slice_cache: Local<Vec<ExtractedSlice>>,
    mut commands: Commands,
    max_width: Res<TextOutlineMaxWidth>,
    mut extracted_sprites: ResMut<ExtractedSprites>,
    mut extracted_slices: ResMut<ExtractedSlices>,
    text2d_query: Extract<
        Query<(
            Entity,
            &ViewVisibility,
            &TextLayoutInfo,
            &TextBounds,
            &Anchor,
            &GlobalTransform,
            &TextOutline,
        )>,
    >,
)
{
    // In bevy v0.20 `extract_text2d_sprite` clears the extracted slices and sprites so we need to patch in our
    // shadow sprites after text has been extracted.
    moved_sprites_cache.append(&mut extracted_sprites.sprites);
    moved_slices_cache.append(&mut extracted_slices.slices);

    aa_slice_cache.clear();
    let max_width = max_width.max_width;
    let mut start = 0;

    for (main_entity, view_visibility, text_layout_info, text_bounds, anchor, global_transform, outline) in
        text2d_query.iter()
    {
        if !view_visibility.get() || outline.width == 0.0 {
            continue;
        }

        let scale_factor = text_layout_info.scale_factor;
        let inverse_scale_factor = scale_factor.recip();
        let scaling = GlobalTransform::from_scale(Vec3::new(inverse_scale_factor, -inverse_scale_factor, 1.));

        let size = Vec2::new(
            text_bounds
                .width
                .unwrap_or(text_layout_info.size.x * inverse_scale_factor),
            text_bounds
                .height
                .unwrap_or(text_layout_info.size.y * inverse_scale_factor),
        );

        let top_left = (Anchor::TOP_LEFT.as_vec() - anchor.as_vec()) * size;
        let transform = *global_transform * GlobalTransform::from_translation(top_left.extend(0.)) * scaling;

        spawn_text_outline_shadows::<ExtractedSlice>(
            &mut start,
            &mut extracted_slices.slices,
            scale_factor,
            max_width,
            outline,
            text_layout_info,
            &mut aa_slice_cache,
            |_, offset, position, rect| ExtractedSlice {
                offset: Vec2::new(position.x, position.y) + offset,
                rect,
                size: rect.size(),
            },
            |color, image, start, len, _glyphs| {
                let render_entity = commands.spawn(TemporaryRenderEntity::default()).id();
                extracted_sprites.sprites.push(ExtractedSprite {
                    main_entity,
                    render_entity,
                    transform,
                    color,
                    image_handle_id: image,
                    flip_y: true,
                    kind: ExtractedSpriteKind::Slices { indices: start..(start + len) },
                });
            },
        );
    }

    // Now we can put back the text sprites.
    let adjustment = extracted_slices.slices.len();
    for extracted in moved_sprites_cache.iter_mut() {
        match &mut extracted.kind {
            ExtractedSpriteKind::Single { .. } => (),
            ExtractedSpriteKind::Slices { indices } => {
                *indices = (indices.start + adjustment)..(indices.end + adjustment);
            }
        }
    }
    extracted_sprites.sprites.append(&mut moved_sprites_cache);
    extracted_slices.slices.append(&mut moved_slices_cache);
}

//-------------------------------------------------------------------------------------------------------------------
