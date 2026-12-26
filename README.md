# TrackVis

<img width="1490" height="1132" alt="spectrumdemo" src="https://github.com/user-attachments/assets/ed62d73b-529f-435c-a758-986c94c10158" />


A rather simple audio spectrum visualiser.
Generates a video file from an audio file.


## usage:

```
trackvis "path to audio file" --fps 60 --fft-size 8192 --smooth -o output.mp4
```

launch flags:

`---fps N` - Defines video framerate [default: 60]

`--fft-size` - FFT window size in samples (power of two) [default: 4096]

`--smooth` - Interpolates the visualiser
