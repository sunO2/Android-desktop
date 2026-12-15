//! Anti-aliased rounded-rectangle primitives for the desktop chrome.
//!
//! SDL2 has no rounded-rect drawing API. We cache one white alpha mask per
//! corner radius, tint it through color/alpha mod, and compose the center and
//! edge strips with normal rect fills. This keeps resizing cheap.

use std::collections::HashMap;

use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Canvas, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};

pub struct Shapes<'a> {
    creator: &'a TextureCreator<WindowContext>,
    corners: HashMap<u32, Texture<'a>>,
}

impl<'a> Shapes<'a> {
    pub fn new(creator: &'a TextureCreator<WindowContext>) -> Self {
        Self {
            creator,
            corners: HashMap::new(),
        }
    }

    fn corner(&mut self, radius: u32) -> Result<&mut Texture<'a>, String> {
        if !self.corners.contains_key(&radius) {
            let size = radius.max(1);
            let mut rgba = vec![0u8; (size * size * 4) as usize];
            let center = size as f32;

            for y in 0..size {
                for x in 0..size {
                    let dx = center - (x as f32 + 0.5);
                    let dy = center - (y as f32 + 0.5);
                    let distance = (dx * dx + dy * dy).sqrt();
                    let coverage = (center - distance + 0.5).clamp(0.0, 1.0);
                    let offset = ((y * size + x) * 4) as usize;
                    rgba[offset] = 255;
                    rgba[offset + 1] = 255;
                    rgba[offset + 2] = 255;
                    rgba[offset + 3] = (coverage * 255.0) as u8;
                }
            }

            let mut texture = self
                .creator
                .create_texture_static(PixelFormatEnum::RGBA32, size, size)
                .map_err(|error| error.to_string())?;
            texture
                .update(None, &rgba, (size * 4) as usize)
                .map_err(|error| error.to_string())?;
            texture.set_blend_mode(BlendMode::BLEND);
            self.corners.insert(radius, texture);
        }

        Ok(self.corners.get_mut(&radius).expect("corner mask"))
    }

    pub fn fill_rounded(
        &mut self,
        canvas: &mut Canvas<Window>,
        rect: Rect,
        radius: u32,
        color: Color,
    ) -> Result<(), String> {
        if rect.width() == 0 || rect.height() == 0 {
            return Ok(());
        }

        let radius = radius.min(rect.width() / 2).min(rect.height() / 2).max(1) as i32;
        let x = rect.x();
        let y = rect.y();
        let width = rect.width() as i32;
        let height = rect.height() as i32;

        canvas.set_draw_color(color);
        if color.a == 255 {
            // Opaque fills can overdraw: two strips are cheaper.
            canvas.fill_rect(Rect::new(
                x + radius,
                y,
                (width - 2 * radius) as u32,
                height as u32,
            ))?;
            canvas.fill_rect(Rect::new(
                x,
                y + radius,
                width as u32,
                (height - 2 * radius) as u32,
            ))?;
        } else {
            // Translucent fills must not overlap or the centre cross becomes
            // visibly darker than the edges.
            canvas.fill_rect(Rect::new(
                x + radius,
                y + radius,
                (width - 2 * radius) as u32,
                (height - 2 * radius) as u32,
            ))?;
            canvas.fill_rect(Rect::new(
                x + radius,
                y,
                (width - 2 * radius) as u32,
                radius as u32,
            ))?;
            canvas.fill_rect(Rect::new(
                x + radius,
                y + height - radius,
                (width - 2 * radius) as u32,
                radius as u32,
            ))?;
            canvas.fill_rect(Rect::new(
                x,
                y + radius,
                radius as u32,
                (height - 2 * radius) as u32,
            ))?;
            canvas.fill_rect(Rect::new(
                x + width - radius,
                y + radius,
                radius as u32,
                (height - 2 * radius) as u32,
            ))?;
        }

        let corners = [
            (x, y, false, false),
            (x + width - radius, y, true, false),
            (x, y + height - radius, false, true),
            (x + width - radius, y + height - radius, true, true),
        ];

        for (corner_x, corner_y, flip_h, flip_v) in corners {
            let texture = self.corner(radius as u32)?;
            texture.set_color_mod(color.r, color.g, color.b);
            texture.set_alpha_mod(color.a);
            canvas.copy_ex(
                texture,
                None,
                Some(Rect::new(corner_x, corner_y, radius as u32, radius as u32)),
                0.0,
                None,
                flip_h,
                flip_v,
            )?;
        }

        Ok(())
    }

    pub fn panel(
        &mut self,
        canvas: &mut Canvas<Window>,
        rect: Rect,
        radius: u32,
        fill: Color,
        border: Color,
    ) -> Result<(), String> {
        self.fill_rounded(canvas, rect, radius, border)?;
        if rect.width() > 2 && rect.height() > 2 {
            self.fill_rounded(
                canvas,
                Rect::new(
                    rect.x() + 1,
                    rect.y() + 1,
                    rect.width() - 2,
                    rect.height() - 2,
                ),
                radius.saturating_sub(1),
                fill,
            )?;
        }
        Ok(())
    }
}
