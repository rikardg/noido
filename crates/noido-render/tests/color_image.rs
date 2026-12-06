//! A rendered page becomes a texture's image with its pixels unchanged.

use epaint::Color32;
use noido_engine::Rgba8Image;
use noido_render::color_image;

#[test]
fn color_image_keeps_the_pixels() {
    // Premultiplied: half-transparent red, then opaque white.
    let pixels = vec![128, 0, 0, 128, 255, 255, 255, 255];
    let image = Rgba8Image::from_premultiplied(2, 1, pixels).unwrap();

    let texture = color_image(image);

    assert_eq!(texture.size, [2, 1]);
    assert_eq!(
        texture.pixels,
        [
            Color32::from_rgba_premultiplied(128, 0, 0, 128),
            Color32::WHITE
        ]
    );
}
