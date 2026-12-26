mod cli;
mod decode;
mod encode;
mod render;
mod spectrum;

use anyhow::{Context, Result, bail};
use clap::Parser;
use cli::Cli;
use std::io::Write;
use std::path::PathBuf;
use std::{env, fs, process};

fn main() -> Result<()> {
    let args = Cli::parse();
    let color = parse_color(&args.color)?;

    if !args.input.exists() {
        bail!("input file not found: {}", args.input.display());
    }
    if args.fps == 0 {
        bail!("fps must be greater than 0");
    }

    let output = args.output.clone().unwrap_or_else(|| {
        args.input
            .file_stem()
            .map(|s| std::path::Path::new(s).with_extension("mp4"))
            .unwrap_or_else(|| PathBuf::from("out.mp4"))
    });

    eprintln!(
        "trackvis: {} -> {} ({}x{} @ {} fps, fft {})",
        args.input.display(),
        output.display(),
        args.width,
        args.height,
        args.fps,
        args.fft_size
    );

    // Temp WAV holding the decoded PCM; fed to ffmpeg as the audio input so
    // A/V sync is exact regardless of the source container.
    let temp_wav = env::temp_dir().join(format!("trackvis_audio_{}.wav", process::id()));

    // ---- Pass 1: decode once to write the temp WAV and count samples. ----
    let (sample_rate, channels, total_samples) = {
        let mut dec = decode::open(&args.input)?;
        let mut wav: Option<decode::WavWriter> = None;
        let mut total = 0u64;
        while let Some(chunk) = dec.next_chunk()? {
            if chunk.frames() == 0 {
                continue;
            }
            if wav.is_none() {
                wav = Some(decode::WavWriter::create(
                    &temp_wav,
                    chunk.sample_rate,
                    chunk.channels as u16,
                )?);
            }
            wav.as_mut().unwrap().write_samples_f32(&chunk.interleaved)?;
            total += chunk.frames() as u64;
        }
        let wav = wav.context("file contains no decodable audio")?;
        let (rate, ch) = (wav.sample_rate, wav.channels);
        wav.finish()?;
        (rate, ch, total)
    };

    if total_samples == 0 {
        bail!("decoded audio is empty");
    }

    // ---- Timing: one video frame per 1/fps second of audio. ----
    let fps = args.fps as f64;
    let hop = (sample_rate as f64 / fps).round().max(1.0) as usize;
    let total_frames = ((total_samples as f64 * fps) / sample_rate as f64)
        .round()
        .max(1.0) as usize;

    eprintln!(
        "audio: {} Hz, {} ch, {:.2}s -> {} frames",
        sample_rate,
        channels,
        total_samples as f64 / sample_rate as f64,
        total_frames
    );

    // ---- Pass 2: decode again, analyze, render, pipe to ffmpeg. ----
    let mut analyzer = spectrum::SpectrumAnalyzer::new(args.fft_size);
    let mut renderer = render::SpectrumRenderer::new(
        args.width,
        args.height,
        color,
        sample_rate,
        args.fft_size,
        args.smooth,
        args.fps,
    );
    let mut enc = encode::Encoder::spawn(
        args.width,
        args.height,
        args.fps,
        &temp_wav,
        &output,
        args.crf,
    )?;

    let mut dec = decode::open(&args.input)?;
    let mut mono: Vec<f32> = Vec::with_capacity(total_samples as usize);
    let mut decoded = 0usize;
    let fft_size = analyzer.fft_size();
    let progress_every = (fps / 2.0).max(1.0) as usize;

    let result = (|| -> Result<()> {
        for frame in 0..total_frames {
            // Make sure we've decoded up to the end of this frame's window.
            let end = (frame + 1) * hop;
            while decoded < end {
                match dec.next_chunk()? {
                    Some(chunk) => {
                        mono.extend_from_slice(&chunk.to_mono());
                        decoded += chunk.frames();
                    }
                    None => break,
                }
            }

            // Sliding window of the latest `fft_size` samples, zero-padded
            // at the start (and end, if the file ran short) of the audio.
            let end = end.min(mono.len());
            let start = end.saturating_sub(fft_size);
            let win_len = end - start;
            let mut window = vec![0f32; fft_size];
            window[fft_size - win_len..].copy_from_slice(&mono[start..end]);

            let db = analyzer.magnitudes_db(&window);
            let rgb = renderer.render_frame(&db);
            enc.write_frame(&rgb)?;

            if frame % progress_every == 0 || frame + 1 == total_frames {
                eprint!(
                    "\r[{:>3.1}%] frame {}/{}",
                    (frame + 1) as f64 * 100.0 / total_frames as f64,
                    frame + 1,
                    total_frames
                );
                std::io::stderr().flush()?;
            }
        }
        Ok(())
    })();

    // Always try to close ffmpeg cleanly, then clean up the temp WAV.
    let finish_result = enc.finish();
    let _ = fs::remove_file(&temp_wav);
    eprintln!();

    result?;
    finish_result?;

    eprintln!("done: {}", output.display());
    Ok(())
}

fn parse_color(s: &str) -> Result<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        bail!("color must be #RRGGBB, got '{}'", s);
    }
    Ok([
        u8::from_str_radix(&s[0..2], 16).context("invalid color (bad hex)")?,
        u8::from_str_radix(&s[2..4], 16).context("invalid color (bad hex)")?,
        u8::from_str_radix(&s[4..6], 16).context("invalid color (bad hex)")?,
    ])
}
