/// Convert a per-frame smoothing coefficient tuned at 60 FPS into the
/// equivalent per-frame coefficient at `fps`, so the trace's real-time
/// attack/release dynamics are identical at any frame rate:
/// residual after one second must be (1 - c60)^60 = (1 - c)^fps.
fn per_frame_coef(c60: f32, fps: u32) -> f32 {
    1.0 - (1.0 - c60).powf(60.0 / fps.max(1) as f32)
}

/// Uniform Catmull-Rom spline evaluation through (p0, p1, p2, p3) at t in [0, 1],
/// interpolating p1 (t=0) to p2 (t=1). C1-continuous, so the curve leaves and
/// enters each control point along a tangent — transitions at any angle.
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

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
    /// Per-column sub-sample positions for smooth mode: [bin base, fraction]
    /// triplets at -0.25 / 0 / +0.25 bins around the column's center
    /// frequency. Taking the max of the interpolated curve at these
    /// sub-positions keeps narrow spikes from falling between columns.
    sub_bins: Vec<[(usize, f32); 3]>,
    floor_db: f32,
    top_db: f32,
    // Smoothing coefficients per frame.
    attack: f32,
    release: f32,
    /// Use Catmull-Rom spline interpolation for the line instead of linear steps.
    smooth: bool,
}

impl SpectrumRenderer {
    pub fn new(
        width: u32,
        height: u32,
        color: [u8; 3],
        sample_rate: u32,
        fft_size: usize,
        smooth: bool,
        fps: u32,
    ) -> Self {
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

        // Smooth mode: cubic interpolation positions in bin space per column.
        let mut sub_bins = Vec::with_capacity(w);
        for x in 0..w {
            let f_center =
                f_min * (nyquist / f_min).powf((x as f32 + 0.5) / (w - 1) as f32);
            let c = f_center / bin_hz;
            let mut triple = [(0usize, 0f32); 3];
            for (i, off) in [-0.25f32, 0.0, 0.25].into_iter().enumerate() {
                let cc = (c + off).clamp(0.0, (bins - 1) as f32);
                let base = ((cc.floor() as usize).min(bins.saturating_sub(3))
                    .min(bins - 1))
                    .max(0);
                let frac = (cc - base as f32).clamp(0.0, 1.0);
                triple[i] = (base, frac);
            }
            sub_bins.push(triple);
        }

        Self {
            width: w,
            height: h,
            color,
            radius: 1,
            smoothed: vec![0.0; w],
            bin_ranges,
            sub_bins,
            floor_db: -75.0,
            top_db: 0.0,
            attack: per_frame_coef(0.5, fps),
            release: per_frame_coef(0.15, fps),
            smooth,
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
            let m = self.column_db(db, x);
            let t = ((m - self.floor_db) / span).clamp(0.0, 1.0);
            let s = &mut self.smoothed[x];
            let coef = if t > *s { self.attack } else { self.release };
            *s += (t - *s) * coef;
            ys[x] = (1.0 - *s) * (h - 1) as f32;
        }

        // Draw the line: linear steps or a Catmull-Rom spline through the
        // same per-column points.
        if self.smooth {
            self.draw_spline(&mut img, &ys);
        } else {
            for i in 0..w - 1 {
                let (y0, y1) = (ys[i], ys[i + 1]);
                let steps = ((y1 - y0).abs().ceil() as usize).max(1);
                for step in 0..=steps {
                    let y = y0 + (y1 - y0) * step as f32 / steps as f32;
                    self.plot(&mut img, i, y);
                }
            }
        }

        img
    }

    /// Magnitude in dB for pixel column `x`.
    ///
    /// Default: max-pool the FFT bins the column covers (angular, but peaks
    /// can never be missed). Smooth: evaluate the spectrum as a continuous
    /// Catmull-Rom curve in frequency (bin) space at the column's center
    /// frequency, so values between bins slope at any angle instead of
    /// stepping; three sub-samples per column protect narrow spikes.
    fn column_db(&self, db: &[f32], x: usize) -> f32 {
        if self.smooth {
            let mut best = f32::NEG_INFINITY;
            for &(base, frac) in &self.sub_bins[x] {
                let at = |k: isize| {
                    db[(base as isize + k).clamp(0, db.len() as isize - 1) as usize]
                };
                best = best.max(catmull_rom(at(-1), at(0), at(1), at(2), frac));
            }
            best
        } else {
            let (lo, hi) = self.bin_ranges[x];
            let mut m = db[lo];
            for b in (lo + 1)..=hi {
                if db[b] > m {
                    m = db[b];
                }
            }
            m
        }
    }

    /// Draw `ys` as a Catmull-Rom spline. Every column point is interpolated
    /// exactly; each segment is subdivided so plotted samples stay <= ~0.5 px
    /// apart, and evaluated y is clamped to the segment's control-point range
    /// so spline overshoot around isolated spikes can't create rings.
    fn draw_spline(&self, img: &mut [u8], ys: &[f32]) {
        let n = ys.len();
        let at = |i: isize| ys[i.clamp(0, n as isize - 1) as usize];

        for i in 0..n - 1 {
            let (p0, p1, p2, p3) = (
                at(i as isize - 1),
                at(i as isize),
                at(i as isize + 1),
                at(i as isize + 2),
            );
            let lo = p0.min(p1).min(p2).min(p3);
            let hi = p0.max(p1).max(p2).max(p3);

            let steps = ((p2 - p1).abs() * 2.0).ceil() as usize;
            let steps = steps.max(2);
            for step in 0..steps {
                let t = step as f32 / steps as f32;
                let y = catmull_rom(p0, p1, p2, p3, t).clamp(lo, hi);
                self.plot(img, i, y);
            }
        }
        // Close the curve at the final column point.
        self.plot(img, n - 1, ys[n - 1]);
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
