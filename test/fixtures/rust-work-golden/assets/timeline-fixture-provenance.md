# Timeline media fixtures

`timeline-fixture.mp4` is an original synthetic one-second 96 x 64 test pattern,
H.264 yuv420p, without audio. It was generated offline with the already pinned
FFmpeg executable (SHA-256 `05f4251bce9293c2ab492cb17ca7724a0ffd0d06c881ba2ee83b82a89c2fc740`):

```
ffmpeg -v error -nostdin -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libx264 -pix_fmt yuv420p -movflags +faststart -an -y timeline-fixture.mp4
```

The resulting file is 6,908 bytes, SHA-256
`8d5aee3da8b818b83987b8026b91ccb1ee3d1dfe53732cc6be0da45c2745d7d4`.
Pinned FFprobe (`51e0780cd881f83749b029ed716cbb841c2eac6289f418050f2f2961b158896b`)
confirmed its codec, dimensions, and one-second duration.

`tone.wav` is the existing original local golden fixture, 16,044 bytes,
SHA-256 `af6d351ebb501dff7a6b053de2b357ef5f873c4962738d7a7fc5c4cd19b98bdc`.
FFprobe confirmed one-second mono PCM at 8 kHz. Neither file contains external content.
