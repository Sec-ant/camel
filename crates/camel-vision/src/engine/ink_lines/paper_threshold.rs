//! Luminance thresholding and connected paper components.

pub(super) fn flood_paper(mask: &mut [u8], width: usize, queue: &mut Vec<usize>, label: u8) {
    let height = mask.len() / width;
    let mut head = 0;
    while head < queue.len() {
        let index = queue[head];
        head += 1;
        let (x, y) = (index % width, index / width);
        for next in [
            x.checked_sub(1).map(|x| y * width + x),
            (x + 1 < width).then_some(index + 1),
            y.checked_sub(1).map(|y| y * width + x),
            (y + 1 < height).then_some(index + width),
        ]
        .into_iter()
        .flatten()
        {
            if mask[next] == 0 {
                mask[next] = label;
                queue.push(next);
            }
        }
    }
}

pub(super) fn luminance(r: u8, g: u8, b: u8) -> u8 {
    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
}

pub(super) fn otsu(histogram: &[u64; 256]) -> (u8, f64) {
    let total: u64 = histogram.iter().sum();
    let sum: u64 = histogram
        .iter()
        .enumerate()
        .map(|(i, &n)| i as u64 * n)
        .sum();
    let (mut count, mut partial) = (0, 0);
    let (mut best, mut threshold) = (0.0, 0);
    for (level, &n) in histogram.iter().enumerate() {
        count += n;
        partial += n * level as u64;
        if count == 0 || count == total {
            continue;
        }
        let difference =
            partial as f64 / count as f64 - (sum - partial) as f64 / (total - count) as f64;
        let variance = count as f64 * (total - count) as f64 * difference.powi(2);
        if variance > best {
            best = variance;
            threshold = level as u8;
        }
    }
    (threshold, best)
}
