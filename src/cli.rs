use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "trackvis",
    about = "Render an audio file as an FFT spectrum video (H.264 + AAC)"
)]
pub struct Cli {
    /// Input audio file (wav, flac, mp3, ogg...)
    pub input: PathBuf,

    /// Output video path [default: <input stem>.mp4]
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Frame width in pixels
    #[arg(long, default_value_t = 1920, value_parser = clap::value_parser!(u32).range(2..=8192))]
    pub width: u32,

    /// Frame height in pixels
    #[arg(long, default_value_t = 1080, value_parser = clap::value_parser!(u32).range(2..=8192))]
    pub height: u32,

    /// Frames per second (video playback rate; higher = smoother trace motion)
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..=999))]
    pub fps: u32,

    /// FFT window size in samples (power of two; larger = finer frequency resolution)
    #[arg(long, default_value_t = 4096, value_parser = parse_fft_size)]
    pub fft_size: usize,

    /// x264 CRF quality (lower = better, 0-51)
    #[arg(long, default_value_t = 18)]
    pub crf: u8,

    /// Spectrum line color as #RRGGBB
    #[arg(long, default_value = "#00FF9C")]
    pub color: String,

    /// Render the spectrum line with Catmull-Rom spline interpolation
    /// (smooth, any-angle transitions instead of angular steps)
    #[arg(long)]
    pub smooth: bool,
}

/// FFT sizes we accept: powers of two in a sane range.
fn parse_fft_size(s: &str) -> Result<usize, String> {
    let v: usize = s
        .parse()
        .map_err(|_| format!("'{s}' is not a number"))?;
    if !v.is_power_of_two() || !(256..=(1 << 20)).contains(&v) {
        return Err(format!(
            "must be a power of two between 256 and 1048576, got '{s}'"
        ));
    }
    Ok(v)
}
