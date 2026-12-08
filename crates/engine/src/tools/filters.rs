//! Small image-processing building blocks on plain `f32` planes.

/// Box blur with radius `r` (window 2r+1), edges handled by shrinking the
/// window. Two running-sum passes: time does not depend on the radius.
pub fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        let mut sum = 0f64;
        let mut count = 0usize;
        for v in row.iter().take(r.min(w - 1) + 1) {
            sum += *v as f64;
            count += 1;
        }
        for x in 0..w {
            out[x] = (sum / count as f64) as f32;
            if x + r + 1 < w {
                sum += row[x + r + 1] as f64;
                count += 1;
            }
            if x >= r {
                sum -= row[x - r] as f64;
                count -= 1;
            }
        }
    }
    let mut dst = vec![0f32; w * h];
    let mut sum = vec![0f64; w];
    let mut count = 0usize;
    for y in 0..r.min(h - 1) + 1 {
        for x in 0..w {
            sum[x] += tmp[y * w + x] as f64;
        }
        count += 1;
    }
    for y in 0..h {
        for x in 0..w {
            dst[y * w + x] = (sum[x] / count as f64) as f32;
        }
        if y + r + 1 < h {
            for x in 0..w {
                sum[x] += tmp[(y + r + 1) * w + x] as f64;
            }
            count += 1;
        }
        if y >= r {
            for x in 0..w {
                sum[x] -= tmp[(y - r) * w + x] as f64;
            }
            count -= 1;
        }
    }
    dst
}

/// Resize one `f32` plane (values 0..1) with a smooth filter.
pub fn resize_plane(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<f32> {
    if w == nw && h == nh {
        return src.to_vec();
    }
    use fast_image_resize as fr;
    let bytes: Vec<u8> = src.iter().flat_map(|v| v.to_le_bytes()).collect();
    let Ok(image) = fr::images::Image::from_vec_u8(w as u32, h as u32, bytes, fr::PixelType::F32) else {
        return vec![0.0; nw * nh];
    };
    let mut dst = fr::images::Image::new(nw as u32, nh as u32, fr::PixelType::F32);
    let opts = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom));
    if fr::Resizer::new().resize(&image, &mut dst, &opts).is_err() {
        return vec![0.0; nw * nh];
    }
    dst.buffer().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// Bilinear sample of a plane at a fractional position, edges repeated.
#[inline]
pub fn bilinear(plane: &[f32], lw: usize, lh: usize, fx: f32, fy: f32) -> f32 {
    let x = fx.clamp(0.0, (lw - 1) as f32);
    let y = fy.clamp(0.0, (lh - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(lw - 1), (y0 + 1).min(lh - 1));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let top = plane[y0 * lw + x0] * (1.0 - tx) + plane[y0 * lw + x1] * tx;
    let bottom = plane[y1 * lw + x0] * (1.0 - tx) + plane[y1 * lw + x1] * tx;
    top * (1.0 - ty) + bottom * ty
}

/// Brightness (0..1) of 8-bit RGB or RGBA pixels.
pub fn luma(data: &[u8], step: usize) -> Vec<f32> {
    data.chunks_exact(step)
        .map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0)
        .collect()
}

/// Guided filter (He, Sun and Tang): smooths `p` while making its edges
/// follow the edges of `guide`. Both are planes of the same size.
pub fn guided_filter(guide: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> (Vec<f32>, Vec<f32>) {
    let mul = |a: &[f32], b: &[f32]| -> Vec<f32> { a.iter().zip(b).map(|(x, y)| x * y).collect() };
    let mean_i = box_blur(guide, w, h, r);
    let mean_p = box_blur(p, w, h, r);
    let corr_i = box_blur(&mul(guide, guide), w, h, r);
    let corr_ip = box_blur(&mul(guide, p), w, h, r);
    let n = w * h;
    let mut a = vec![0f32; n];
    let mut b = vec![0f32; n];
    for i in 0..n {
        let var = corr_i[i] - mean_i[i] * mean_i[i];
        let cov = corr_ip[i] - mean_i[i] * mean_p[i];
        a[i] = cov / (var + eps);
        b[i] = mean_p[i] - a[i] * mean_i[i];
    }
    (box_blur(&a, w, h, r), box_blur(&b, w, h, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_blur_keeps_flat_areas_and_the_average() {
        let flat = vec![0.5f32; 20 * 10];
        assert!(box_blur(&flat, 20, 10, 3).iter().all(|v| (v - 0.5).abs() < 1e-6));
        let mut spike = vec![0f32; 9 * 9];
        spike[4 * 9 + 4] = 81.0;
        let b = box_blur(&spike, 9, 9, 1);
        assert!((b[4 * 9 + 4] - 9.0).abs() < 1e-4);
        assert!((b[3 * 9 + 3] - 9.0).abs() < 1e-4);
        assert_eq!(b[0], 0.0);
    }

    #[test]
    fn guided_filter_follows_the_guide_edge() {
        // A soft mask edge that is two pixels off the picture's real edge.
        let (w, h) = (40, 8);
        let guide: Vec<f32> = (0..w * h).map(|i| if i % w < 20 { 0.1 } else { 0.9 }).collect();
        let p: Vec<f32> = (0..w * h).map(|i| ((i % w) as f32 - 14.0).clamp(0.0, 8.0) / 8.0).collect();
        let (a, b) = guided_filter(&guide, &p, w, h, 6, 1e-4);
        let q = |x: usize| a[3 * w + x] * guide[3 * w + x] + b[3 * w + x];
        assert!(q(19) < 0.45 && q(20) > 0.55, "edge did not snap: {} {}", q(19), q(20));
    }

    #[test]
    fn resize_plane_sizes() {
        let src = vec![1.0f32; 16 * 8];
        let out = resize_plane(&src, 16, 8, 32, 20);
        assert_eq!(out.len(), 32 * 20);
        assert!(out.iter().all(|v| (v - 1.0).abs() < 1e-3));
    }
}
