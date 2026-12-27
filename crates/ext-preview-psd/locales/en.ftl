# ext-preview-psd — English, the fallback language.

preview-psd-file-info = File info
# The section with the names of the layers and groups.
preview-psd-layers = Layers

# The rows of the file info.
preview-psd-format = Format
preview-psd-dimensions = Dimensions
preview-psd-colour-mode = Colour mode
preview-psd-depth = Depth
preview-psd-resolution = Resolution
preview-psd-size = Size
preview-psd-bits = { $bits } bits per channel

# What a row of the section Layers names.
preview-psd-layer = Layer
preview-psd-group = Group
# The last row of a list that is cut short.
preview-psd-more = More
preview-psd-more-count = { $count } not listed
preview-psd-unread = The rest of the list is damaged.

# The colour modes, as Photoshop names them.
preview-psd-bitmap = Bitmap
preview-psd-grey = Greyscale
preview-psd-indexed = Indexed
preview-psd-rgb = RGB
preview-psd-cmyk = CMYK
preview-psd-multichannel = Multichannel
preview-psd-duotone = Duotone
preview-psd-lab = Lab

# The line under the picture: the colour mode with its depth, the layers and
# what is not as in Photoshop.
preview-psd-mode = { $mode } { $bits }-bit
preview-psd-layer-count = { $count ->
    [one] { $count } layer
   *[other] { $count } layers
}
preview-psd-simple-colours = colours converted simply
preview-psd-in-greys = shown in greys
preview-psd-no-spots = without the spot colours
preview-psd-no-profile = colour profile not applied
preview-psd-partly-damaged = partly damaged
preview-psd-maybe-blank = may be blank: marked as having no merged picture

# Why there is no picture; sentences in the pane.
preview-psd-no-picture = This file has no merged picture: it was saved in Photoshop without Maximize Compatibility.
preview-psd-unsupported = Pictures of the colour mode { $mode } with { $bits } bits per channel cannot be shown.
preview-psd-packed = The merged picture is packed in a way that is not supported.
preview-psd-damaged = This file is damaged or incomplete.
preview-psd-unknown = This is not a Photoshop file of a known kind.
preview-psd-too-large = This picture is too large to preview: { $width } × { $height } pixels.
preview-psd-too-large-to-hold = Files over { $size } can only be previewed from a folder on this computer.
preview-psd-changed = This file was changed in the meantime.
# Before the small picture that is shown instead.
preview-psd-thumbnail-instead = The thumbnail in the file:
# The same picture for a screen reader.
preview-psd-thumbnail = Thumbnail

# The plugin itself, under Extensions and in the settings.
plugin-preview-psd-name = Photoshop preview
plugin-preview-psd-description = Previews Photoshop files, PSD and PSB: the merged picture and the names of the layers.
