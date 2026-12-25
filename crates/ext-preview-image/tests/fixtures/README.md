# AVIF test pictures

Made with `avifenc` 1.0.4 (libavif) and, for `anim`, Pillow 13, from a
picture whose quarters are red, green, blue and white, so that every turn and
mirroring shows. 48×32 pixels, `grid` 128×128.

| File | What it is | How |
| --- | --- | --- |
| `plain.avif` | 8 bits a channel, no transparency | `avifenc -q 85 -s 4 -y 444` (all of the following too) |
| `alpha.avif` | the right half transparent | from a PNG with transparency |
| `premultiplied.avif` | the same, the colours multiplied with it | `-p` |
| `turned.avif` | turned a quarter to the left by the container; EXIF with orientation 6, a camera and a date | `--irot 1 --exif` |
| `mirrored.avif` | the same turn, then top and bottom swapped | `--irot 1 --imir 0` |
| `deep.avif` | 10 bits a channel | `-d 10` |
| `grey.avif` | brightness only | `-y 400` |
| `grid.avif` | four tiles of 64×64 with transparency | `--grid 2x2` |
| `gridpre.avif` | four tiles, half transparent all over, the colours multiplied with it | `--grid 2x2 -p` |
| `cropped.avif` | 48×32 within a coded picture of 64×64 | `--crop 0,0,48,32` |
| `anim.avif` | an animation; its second picture is upside down | `save(…, save_all=True)` |
