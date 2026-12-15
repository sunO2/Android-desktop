//! Tiny fontdue → SDL texture text renderer for window titles and the dock.
//!
//! Textures are cached by (size, text) in two levels so cache lookups borrow
//! `&str` directly and never allocate on the hot rendering path.

use std::collections::HashMap;

use fontdue::layout::{CoordinateSystem, Layout, LayoutSettings, TextStyle};
use fontdue::{Font, FontSettings};
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Canvas, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};

const FONT_BYTES: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");
const MAX_CACHED_ENTRIES: usize = 768;

struct TextEntry<'a> {
    texture: Texture<'a>,
    width: u32,
    height: u32,
}

pub struct TextRenderer<'a> {
    font: Font,
    cache: HashMap<u32, HashMap<String, TextEntry<'a>>>,
    entries: usize,
}

impl<'a> TextRenderer<'a> {
    pub fn new() -> Result<Self, String> {
        let font = Font::from_bytes(FONT_BYTES, FontSettings::default())
            .map_err(|error| format!("load font: {error}"))?;
        Ok(Self {
            font,
            cache: HashMap::new(),
            entries: 0,
        })
    }

    fn cached(&self, text: &str, size: f32) -> Option<(u32, u32)> {
        self.cache
            .get(&size.to_bits())
            .and_then(|by_text| by_text.get(text))
            .map(|entry| (entry.width, entry.height))
    }

    pub fn measure(&self, text: &str, size: f32) -> (u32, u32) {
        if text.is_empty() {
            return (0, 0);
        }
        if let Some(dimensions) = self.cached(text, size) {
            return dimensions;
        }
        let (width, height, _) = rasterize(&self.font, text, size);
        (width, height)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        creator: &'a TextureCreator<WindowContext>,
        canvas: &mut Canvas<Window>,
        text: &str,
        size: f32,
        x: i32,
        y: i32,
        color: Color,
    ) -> Result<(u32, u32), String> {
        if text.is_empty() {
            return Ok((0, 0));
        }

        let key = size.to_bits();
        let need_texture = self
            .cache
            .get(&key)
            .map(|by_text| !by_text.contains_key(text))
            .unwrap_or(true);

        if need_texture {
            if self.entries >= MAX_CACHED_ENTRIES {
                self.cache.clear();
                self.entries = 0;
            }

            let (width, height, rgba) = rasterize(&self.font, text, size);
            if width == 0 || height == 0 {
                return Ok((0, 0));
            }

            let mut texture = creator
                .create_texture_static(PixelFormatEnum::RGBA32, width, height)
                .map_err(|error| error.to_string())?;
            texture
                .update(None, &rgba, (width * 4) as usize)
                .map_err(|error| error.to_string())?;
            texture.set_blend_mode(BlendMode::BLEND);

            self.cache.entry(key).or_default().insert(
                text.to_string(),
                TextEntry {
                    texture,
                    width,
                    height,
                },
            );
            self.entries += 1;
        }

        let entry = self
            .cache
            .get_mut(&key)
            .and_then(|by_text| by_text.get_mut(text))
            .expect("text cache entry");
        entry.texture.set_color_mod(color.r, color.g, color.b);
        entry.texture.set_alpha_mod(color.a);
        canvas
            .copy(
                &entry.texture,
                None,
                Some(Rect::new(x, y, entry.width, entry.height)),
            )
            .map_err(|error| error.to_string())?;

        Ok((entry.width, entry.height))
    }
}

fn rasterize(font: &Font, text: &str, size: f32) -> (u32, u32, Vec<u8>) {
    let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
    layout.reset(&LayoutSettings::default());
    layout.append(&[font], &TextStyle::new(text, size, 0));

    let glyphs = layout.glyphs();
    if glyphs.is_empty() {
        return (0, 0, Vec::new());
    }

    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;

    for glyph in glyphs {
        min_x = min_x.min(glyph.x);
        min_y = min_y.min(glyph.y);
        max_x = max_x.max(glyph.x + glyph.width as f32);
        max_y = max_y.max(glyph.y + glyph.height as f32);
    }

    let width = (max_x - min_x).ceil().max(1.0) as u32;
    let height = (max_y - min_y).ceil().max(1.0) as u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    for glyph in glyphs {
        let (metrics, bitmap) = font.rasterize_config(glyph.key);
        let origin_x = (glyph.x - min_x).round() as i32;
        let origin_y = (glyph.y - min_y).round() as i32;

        for row in 0..metrics.height {
            for column in 0..metrics.width {
                let alpha = bitmap[row * metrics.width + column];
                if alpha == 0 {
                    continue;
                }
                let x = origin_x + column as i32;
                let y = origin_y + row as i32;
                if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                    continue;
                }
                let offset = ((y as u32 * width + x as u32) * 4) as usize;
                rgba[offset] = 255;
                rgba[offset + 1] = 255;
                rgba[offset + 2] = 255;
                rgba[offset + 3] = alpha;
            }
        }
    }

    (width, height, rgba)
}
