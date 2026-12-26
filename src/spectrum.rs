use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

/// Computes per-frame FFT magnitudes in dB.
pub struct SpectrumAnalyzer {
    fft_size: usize,
    bins: usize,
    hann: Vec<f32>,
    planner: FftPlanner<f32>,
    buffer: Vec<Complex<f32>>,
}

impl SpectrumAnalyzer {
    pub fn new(fft_size: usize) -> Self {
        assert!(fft_size.is_power_of_two() && fft_size >= 2, "fft_size must be a power of two >= 2");
        let hann: Vec<f32> = (0..fft_size)
            .map(|i| {
                0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (fft_size - 1) as f32).cos())
            })
            .collect();
        Self {
            fft_size,
            bins: fft_size / 2,
            hann,
            planner: FftPlanner::new(),
            buffer: vec![Complex::default(); fft_size],
        }
    }

    pub fn fft_size(&self) -> usize {
        self.fft_size
    }

    /// `window` must be exactly `fft_size` samples.
    /// Returns magnitude in dB per bin (0..fft_size/2), normalized so a
    /// full-scale sine reads ~0 dB.
    pub fn magnitudes_db(&mut self, window: &[f32]) -> Vec<f32> {
        debug_assert_eq!(window.len(), self.fft_size);
        for (i, s) in window.iter().enumerate() {
            self.buffer[i] = Complex::new(s * self.hann[i], 0.0);
        }
        self.planner.plan_fft_forward(self.fft_size).process(&mut self.buffer);

        let scale = 4.0 / self.fft_size as f32;
        (0..self.bins)
            .map(|k| {
                let c = self.buffer[k];
                let mag = (c.re * c.re + c.im * c.im).sqrt() * scale;
                20.0 * (mag + 1e-7).log10()
            })
            .collect()
    }
}
