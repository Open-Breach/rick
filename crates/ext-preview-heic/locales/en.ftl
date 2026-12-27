# ext-preview-heic — English, the fallback language.

preview-heic-file-info = File info
preview-heic-exif = EXIF
preview-heic-library = libheif library (file or folder)

# The rows of the file info.
preview-heic-name = Name
preview-heic-format = Format
preview-heic-dimensions = Dimensions
preview-heic-size = Size
preview-heic-camera = Camera
preview-heic-model = Model
preview-heic-lens = Lens
preview-heic-taken = Taken
preview-heic-exposure = Exposure
preview-heic-aperture = Aperture
preview-heic-iso = ISO
preview-heic-focal-length = Focal length
preview-heic-preview = Preview

# Why a photo could not be shown.
preview-heic-damaged = this photo is damaged or incomplete
# $version is the one of the libheif on this machine, $reason its own words.
preview-heic-unread = libheif { $version } cannot read this photo: { $reason }
preview-heic-too-large = this photo is too large to show ({ $size } pixels)
preview-heic-file-too-large = this photo is larger than { $size }
preview-heic-no-decoder = libheif cannot decode this photo: { $reason }

# The card of a machine without the library or its decoder. The decoder
# stands where a library's name does: "Needs …, which was not found".
preview-heic-decoder = the HEVC decoder of libheif
preview-heic-not-found = { $name } not found
preview-heic-needed = { $name } is needed to show this file and was not found.
preview-heic-what-libheif-does = Rick shows HEIC photos with libheif and its HEVC decoder ({ $address }). Rick does not come with them.
preview-heic-looked-in = Looked in:
preview-heic-not-there = { $path }: not there
preview-heic-without-decoder = { $path }: libheif { $version } without an HEVC decoder
preview-heic-after-restart = { $path }: another libheif is loaded; choose this one with Browse… and start Rick again
preview-heic-system-loader = the system loader: { $error }

# The plugin itself, under Extensions and in the settings.
plugin-preview-heic-name = HEIC preview
plugin-preview-heic-description = Previews HEIC photos, as iPhones take them, with their EXIF data. Needs libheif with an HEVC decoder on your machine.
