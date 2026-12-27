# HEIC test pictures

Made with the C interface of libheif 1.17.6 and its x265 encoder, `deep` with
its `heif-enc`. The picture is three upright bars, red, green and blue from
the left, with a white block in the top left corner (not in `deep`), so that
every turn and mirroring shows. No photo of anyone is among them.

| File | What it is | How |
| --- | --- | --- |
| `turned.heic` | 192×128, turned a quarter to the right by the container, as an iPhone stores a portrait photo; EXIF with orientation 6, which says the same, and the camera, lens, date and exposure of an iPhone 15 | `heif_orientation_rotate_90_cw`, `heif_context_add_exif_metadata` with a block written by `exiftool` |
| `mirrored.heic` | 192×128, left and right swapped by the container | `heif_orientation_flip_horizontally` |
| `alpha.heic` | 64×64, the lower half transparent | from a picture with transparency |
| `thumbnail.heic` | 1024×768 with a small picture of 256×192 | `heif_context_encode_thumbnail` |
| `lying.heic` | a grid of 8×8 tiles of 1536×1536, all the same one, whose `ispe` says 64×64: 4 KB that decode to 150 million pixels | the coded tile from `heif-enc`, the boxes around it written by a script |
| `cropped.heic` | the same grid with its true size and a `clap` of 64×64 | the same |
| `deep.heic` | 64×48, 10 bits a channel, the left half red and the right one blue | `heif-enc -b 10 -q 90` |
