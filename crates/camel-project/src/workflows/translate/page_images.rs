//! Image inputs for visual translation.

use camel::{Page, translation::VisualCrop};

use crate::Error;

pub(super) fn page_jpeg(image: image::RgbImage) -> Result<Vec<u8>, Error> {
    let mut image = image::DynamicImage::ImageRgb8(image);
    if image.width().max(image.height()) > 1600 {
        image = image.resize(1600, 1600, image::imageops::FilterType::Triangle);
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&image)?;
    Ok(bytes)
}

pub(super) fn small_region_crops(
    image: &image::RgbImage,
    page: &Page,
    missing: &[u32],
) -> Result<Vec<VisualCrop>, Error> {
    let longest = image.width().max(image.height());
    let mut regions: Vec<_> = page
        .regions
        .iter()
        .filter(|region| {
            missing.contains(&region.block.id)
                && !region.block.words.is_empty()
                && u64::from(region.block.bounds.height) * 1600 < u64::from(longest) * 18
        })
        .collect();
    regions.sort_by_key(|region| region.block.bounds.height);
    let mut crops = Vec::new();
    for region in regions.into_iter().take(6) {
        let bounds = region.block.bounds;
        let margin = bounds.height.max(16).saturating_mul(2);
        let x = bounds.x.saturating_sub(margin);
        let y = bounds.y.saturating_sub(margin);
        let right = bounds.right().saturating_add(margin).min(image.width());
        let bottom = bounds.bottom().saturating_add(margin).min(image.height());
        if x >= right || y >= bottom {
            continue;
        }
        let crop = image::imageops::crop_imm(image, x, y, right - x, bottom - y).to_image();
        let largest = crop.width().max(crop.height());
        let scale = (512.0 / largest as f32).clamp(1.0, 4.0);
        let crop = if scale > 1.0 {
            image::imageops::resize(
                &crop,
                (crop.width() as f32 * scale).round() as u32,
                (crop.height() as f32 * scale).round() as u32,
                image::imageops::FilterType::CatmullRom,
            )
        } else {
            crop
        };
        crops.push(VisualCrop {
            region_id: region.block.id,
            jpeg: page_jpeg(crop)?,
        });
    }
    Ok(crops)
}
