/// Software renderer: black background, a single "deformed line" of spectrum
/// magnitude vs. log-frequency, drawn as a thick polyline.
pub struct SpectrumRenderer {
    width: usize,
    height: usize,
    color: [u8; 3],
    /// Half-thickness of the line in pixels.
    radius: i32,
    /// Per-column smoothing state (0..1, 1 = loudest).
    smoothed: Vec<f32>,
    /// Per-column [bin_lo, bin_hi] range into the FFT bins (max-pooled).
    bin_ranges: Vec<(usize, usize)>,
    floor_db: f32,
    top_db: f32,
    // Smoothing coefficients per frame.
    attack: f32,
    release: f32,
}

impl SpectrumRenderer {
    pub fn new(width: u32, height: u32, color: [u8; 3], sample_rate: u32, fft_size: usize) -> Self {
        let w = width as usize;
        let h = height as usize;
        assert!(w >= 2 && h >= 2, "resolution must be at least 2x2");

        let nyquist = sample_rate as f32 / 2.0;
        let f_min = 20.0f32.min(nyquist);
        let bin_hz = sample_rate as f32 / fft_size as f32;
        let bins = fft_size / 2;

        // Log-spaced frequency for each pixel column; map to FFT bin ranges.
        let mut bin_ranges = Vec::with_capacity(w);
        for x in 0..w {
            let f0 = f_min * (nyquist / f_min).powf(x as f32 / (w - 1) as f32);
            let f1 = f_min * (nyquist / f_min).powf((x + 1) as f32 / (w - 1) as f32);
            let lo = ((f0 / bin_hz).floor().max(0.0) as usize).min(bins - 1);
            let hi = if lo + 1 >= bins {
                bins - 1
            } else {
                ((f1 / bin_hz).ceil() as usize).clamp(lo + 1, bins - 1)
            };
            bin_ranges.push((lo, hi));
        }

        Self {
            width: w,
            height: h,
            color,
            radius: 1,
            smoothed: vec![0.0; w],
            bin_ranges,
            floor_db: -75.0,
            top_db: 0.0,
            attack: 0.5,
            release: 0.15,
        }
    }

    /// Render one frame from per-bin dB values. Returns an RGB24 buffer.
    pub fn render_frame(&mut self, db: &[f32]) -> Vec<u8> {
        let (w, h) = (self.width, self.height);
        let mut img = vec![0u8; w * h * 3]; // black background

        // Map bins -> per-column height (0..1), with temporal smoothing.
        let mut ys = vec![0f32; w];
        let span = self.top_db - self.floor_db;
        for x in 0..w {
            let (lo, hi) = self.bin_ranges[x];
            let mut m = db[lo];
            for b in (lo + 1)..=hi {
                if db[b] > m {
                    m = db[b];
                }
            }
            let t = ((m - self.floor_db) / span).clamp(0.0, 1.0);
            let s = &mut self.smoothed[x];
            let coef = if t > *s { self.attack } else { self.release };
            *s += (t - *s) * coef;
            ys[x] = (1.0 - *s) * (h - 1) as f32;
        }

        // Draw the polyline segment by segment.
        for i in 0..w - 1 {
            let (y0, y1) = (ys[i], ys[i + 1]);
            let steps = ((y1 - y0).abs().ceil() as usize).max(1);
            for step in 0..=steps {
                let y = y0 + (y1 - y0) * step as f32 / steps as f32;
                self.plot(&mut img, i, y);
            }
        }

        img
    }

    /// Fill a square brush of the line color at (x, y).
    fn plot(&self, img: &mut [u8], x: usize, y: f32) {
        let yc = y.round() as i64;
        let (w, h) = (self.width as i64, self.height as i64);
        let r = self.radius as i64;
        for dy in -r..=r {
            let py = yc + dy;
            if py < 0 || py >= h {
                continue;
            }
            for dx in -r..=r {
                let px = x as i64 + dx;
                if px < 0 || px >= w {
                    continue;
                }
                let idx = (py * w + px) as usize * 3;
                img[idx] = self.color[0];
                img[idx + 1] = self.color[1];
                img[idx + 2] = self.color[2];
            }
        }
    }
}
