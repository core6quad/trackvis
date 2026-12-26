use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;

/// Spawns ffmpeg and pipes raw RGB24 frames into its stdin.
pub struct Encoder {
    stdin: Option<ChildStdin>,
    child: Child,
    stderr: thread::JoinHandle<String>,
}

impl Encoder {
    pub fn spawn(
        width: u32,
        height: u32,
        fps: u32,
        audio_wav: &Path,
        output: &Path,
        crf: u8,
    ) -> Result<Encoder> {
        let mut child = Command::new("ffmpeg")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-s",
                &format!("{width}x{height}"),
                "-framerate",
                &fps.to_string(),
                "-i",
                "pipe:0",
                "-i",
                &audio_wav.display().to_string(),
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-crf",
                &crf.to_string(),
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "320k",
                "-movflags",
                "+faststart",
                "-shortest",
                &output.display().to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("failed to spawn ffmpeg — is it installed and on PATH?")?;

        let stdin = child.stdin.take().context("ffmpeg has no stdin")?;
        let stderr = child.stderr.take().context("ffmpeg has no stderr")?;
        let stderr_handle = thread::spawn(move || {
            let mut buf = stderr;
            let mut text = String::new();
            let _ = buf.read_to_string(&mut text);
            text
        });

        Ok(Encoder {
            stdin: Some(stdin),
            child,
            stderr: stderr_handle,
        })
    }

    pub fn write_frame(&mut self, rgb: &[u8]) -> Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .context("encoder already finished")?;
        stdin
            .write_all(rgb)
            .context("failed to write frame to ffmpeg (did it exit?)")?;
        Ok(())
    }

    /// Close stdin, wait for ffmpeg, and surface any error output.
    pub fn finish(mut self) -> Result<()> {
        drop(self.stdin.take());
        let status = self
            .child
            .wait()
            .context("failed to wait for ffmpeg")?;
        let stderr_text = self.stderr.join().unwrap_or_default();
        if !status.success() {
            let code = status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".to_string());
            bail!("ffmpeg exited with {code}:\n{stderr_text}");
        }
        Ok(())
    }
}
