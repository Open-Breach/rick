# ext-preview-raw — English, the fallback language.

preview-raw-file-info = File info
preview-raw-exif = EXIF

# The rows of the file info.
preview-raw-format = Format
preview-raw-dimensions = Dimensions
preview-raw-picture = Embedded picture
preview-raw-size = Size
preview-raw-camera = Camera
preview-raw-model = Model
preview-raw-lens = Lens
preview-raw-taken = Taken
preview-raw-exposure = Exposure
preview-raw-aperture = Aperture
preview-raw-iso = ISO
preview-raw-focal-length = Focal length

# The line under the photo, after its format and size: the size of the
# embedded picture, which is what shows.
preview-raw-embedded = preview { $size }

# Why a photo could not be shown.
preview-raw-no-picture = this { $format } file has no embedded picture that could be shown
preview-raw-too-large = the picture in this { $format } file is too large to show ({ $size } pixels)
preview-raw-damaged = this { $format } file is damaged or incomplete
preview-raw-picture-damaged = the picture in this { $format } file is damaged

# The plugin itself, under Extensions and in the settings.
plugin-preview-raw-name = Camera RAW preview
plugin-preview-raw-description = Previews camera RAW photos (CR2, CR3, NEF, ARW, DNG) through the JPEG picture the camera put in them, with their EXIF data.
