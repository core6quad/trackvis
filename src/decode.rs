use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// One decoded packet, resampled to interleaved f32 in [-1, 1].
pub struct Chunk {
    pub interleaved: Vec<f32>,
    pub sample_rate: u32,
    pub channels: usize,
}

impl Chunk {
    /// Number of sample frames (per channel).
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.interleaved.len() / self.channels
        }
    }

    /// Downmix to mono by averaging channels.
    pub fn to_mono(&self) -> Vec<f32> {
        if self.channels <= 1 {
            return self.interleaved.clone();
        }
        self.interleaved
            .chunks(self.channels)
            .map(|frame| frame.iter().sum::<f32>() / self.channels as f32)
            .collect()
    }
}

/// Wraps symphonia: opens a file, finds the first audio track, decodes to f32.
pub struct Decoder {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
}

pub fn open(path: &Path) -> Result<Decoder> {
    let file =
        File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .with_context(|| format!("unsupported or unreadable audio format: {}", path.display()))?;

    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .context("no audio track found in file")?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .context("failed to create decoder (codec unsupported?)")?;

    Ok(Decoder {
        format: probed.format,
        decoder,
        track_id,
    })
}

impl Decoder {
    /// Decode the next packet belonging to the audio track.
    /// Returns `Ok(None)` at end of file.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk>> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(None)
                }
                Err(e) => return Err(e.into()),
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            let decoded = self
                .decoder
                .decode(&packet)
                .context("failed to decode audio packet")?;

            let spec = *decoded.spec();
            if spec.channels.count() == 0 {
                continue;
            }

            let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buf.copy_interleaved_ref(decoded);

            return Ok(Some(Chunk {
                interleaved: buf.samples().to_vec(),
                sample_rate: spec.rate,
                channels: spec.channels.count(),
            }));
        }
    }
}

/// Minimal 16-bit PCM WAV writer (for the temp audio track fed to ffmpeg).
pub struct WavWriter {
    file: BufWriter<File>,
    pub sample_rate: u32,
    pub channels: u16,
    data_bytes: u64,
}

impl WavWriter {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> Result<Self> {
        let mut file = BufWriter::new(File::create(path)
            .with_context(|| format!("failed to create {}", path.display()))?);

        // Header with placeholder sizes; patched in finish().
        file.write_all(b"RIFF")?;
        file.write_all(&[0u8; 4])?;
        file.write_all(b"WAVE")?;
        file.write_all(b"fmt ")?;
        file.write_all(&16u32.to_le_bytes())?; // fmt chunk size
        file.write_all(&1u16.to_le_bytes())?; // PCM
        file.write_all(&channels.to_le_bytes())?;
        file.write_all(&sample_rate.to_le_bytes())?;
        let byte_rate = sample_rate * channels as u32 * 2;
        file.write_all(&byte_rate.to_le_bytes())?;
        file.write_all(&((channels as u32 * 2) as u16).to_le_bytes())?;
        file.write_all(&16u16.to_le_bytes())?; // bits per sample
        file.write_all(b"data")?;
        file.write_all(&[0u8; 4])?;

        Ok(Self {
            file,
            sample_rate,
            channels,
            data_bytes: 0,
        })
    }

    pub fn write_samples_f32(&mut self, samples: &[f32]) -> Result<()> {
        let mut buf = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            buf.extend_from_slice(&v.to_le_bytes());
        }
        self.file.write_all(&buf)?;
        self.data_bytes += buf.len() as u64;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        if self.data_bytes > u32::MAX as u64 {
            bail!("decoded audio exceeds 4 GB WAV limit");
        }
        self.file.flush()?;
        let mut file = self.file.into_inner()?;
        file.seek(SeekFrom::Start(4))?;
        file.write_all(&((36 + self.data_bytes) as u32).to_le_bytes())?;
        file.seek(SeekFrom::Start(40))?;
        file.write_all(&(self.data_bytes as u32).to_le_bytes())?;
        file.flush()?;
        Ok(())
    }
}
